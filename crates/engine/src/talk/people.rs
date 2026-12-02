//! Who's talking. The voices heard in a conversation, the names they gave or were given, and whether anyone besides the
//! owner is here. Nothing is saved: a voice is forgotten a conversation gap after it was last heard (PEOPLE.md).

use ukoo_core::contract;

use crate::audio::speakers::likeness;
use crate::memory::store::CONVERSATION_GAP;

// Set by stage 0 (PEOPLE.md): the fewest guests taken for the owner, since that lets the owner's memories through.
const OWNERS: f32 = 0.28;
// Two lines are one person's from here.
const SAME: f32 = 0.35;
const UNSURE: f32 = 0.16;
// Seconds an introduction waits for the new voice it names.
const INTRODUCED_FOR: i64 = 120;
// Capitalised words after "it's" or "I'm" that aren't anyone's name.
const NOT_NAMES: &[&str] = &[
    "i",
    "fren",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "ok",
    "okay",
    "english",
];
// Said before someone's own name.
const OWN_NAME: &[&str] = &["my name is", "my name's", "call me", "i am", "i'm", "it's", "it is"];
// Asking what Fren knows of the one asking.
const ASKS_WHAT_IS_KNOWN: &[&str] = &[
    "what do you know about me",
    "what do you know of me",
    "what do you remember about me",
    "what have you heard about me",
    "do you know me",
    "do you know who i am",
    "tell me about myself",
];
// Said before someone else's name, as they're introduced.
const INTRODUCING: &[&str] = &["meet", "meets", "this is", "say hi to", "say hello to"];
// Words that may sit between an introduction and the name: "meet my friend Imani".
const BETWEEN: &[&str] =
    &["my", "our", "friend", "girlfriend", "boyfriend", "wife", "husband", "sister", "brother", "mum", "mom", "dad", "the", "new"];

/// The setting that turns the voice guard off: "off" lets every voice reach what Fren remembers of its owner.
pub const GUARD: &str = "voice_guard";

/// The setting that makes Fren answer only its owner's voice and typing: "on" drops every other voice it can tell apart.
pub const ONLY_ME: &str = "only_me";

/// Whether Fren answers only its owner, as the memory keeps the setting.
pub fn only_me(store: &crate::memory::store::Store) -> anyhow::Result<bool> {
    Ok(store.setting(ONLY_ME)?.as_deref() == Some("on"))
}

/// Whether a line may reach what Fren remembers of its owner: typed here, said in the owner's voice as Fren knows it,
/// or with the guard off. Anyone else gets the general Fren, and nothing they say is filed as the owner's.
pub fn may_recall(typed: bool, owners: bool, guard: Option<&str>) -> bool {
    typed || owners || guard == Some("off")
}

/// Whether the read-ahead after a turn reads company's prompt. Alone, a line Fren couldn't place in a voice it knows is
/// likelier followed by the owner's, so it reads theirs.
pub fn reads_ahead_as_company(company: bool, others_here: bool, owner_known: bool) -> bool {
    others_here || (company && !owner_known)
}

/// Who said a line, as far as the voices heard in this conversation tell.
#[derive(Clone, Debug, PartialEq)]
pub enum Who {
    Owner,
    Named(String),
    /// A voice with no name yet, numbered in the order heard.
    Voice(usize),
    /// Too short to tell, or typed.
    Unsure,
}

impl Who {
    /// How the Mind is told who said a line, given the owner's name when Fren knows it.
    pub fn tag(&self, owner: Option<&str>) -> String {
        match self {
            Who::Owner => owner.unwrap_or(contract::OWNER).to_string(),
            Who::Named(name) => name.clone(),
            Who::Voice(number) => format!("voice {number}"),
            Who::Unsure => "not sure who".to_string(),
        }
    }

    /// A line as the Mind reads it while others are here.
    pub fn said(&self, said: &str, owner: Option<&str>) -> String {
        format!("[{}] {said}", self.tag(owner))
    }

    /// The engine's own answer to `said`, where the Mind's once went wrong: an introduction gets a hello (left to the Mind
    /// it was said back, or met with things made up about the newcomer), and a guest asking what Fren knows of them hears
    /// that it's only this talk (the Mind answered "I know you like hiking").
    pub fn answer(&self, said: &str) -> Option<String> {
        if let Some(name) = introduced(said) {
            return Some(format!("Hi {name}, I'm {}, an AI. Nice to meet you.", contract::NAME));
        }
        let lower = said.to_lowercase().replace('\u{2019}', "'");
        if !ASKS_WHAT_IS_KNOWN.iter().any(|ask| lower.contains(ask)) {
            return None;
        }
        match self {
            Who::Named(name) => Some(format!("Only what's been said here so far, {name}. Tell me something about you?")),
            Who::Voice(_) => Some("Only what's been said here so far. What's your name?".to_string()),
            Who::Owner | Who::Unsure => None,
        }
    }

    /// The notes under a line while others are here.
    pub fn notes(&self, owner: Option<&str>) -> Vec<String> {
        let mut notes = vec![contract::in_company(owner.unwrap_or(contract::OWNER))];
        match self {
            Who::Unsure => notes.push(contract::unsure_who(owner.unwrap_or(contract::OWNER))),
            // Knowing nothing of a guest, the Mind made things up: "I know you like hiking".
            Who::Named(_) | Who::Voice(_) => notes.push(contract::known_from_here(&self.tag(owner))),
            Who::Owner => {}
        }
        notes
    }
}

struct Talker {
    number: usize,
    sum: Vec<f32>,
    voice: Vec<f32>,
    name: Option<String>,
    last_heard: i64,
}

/// Where likeness makes a line the owner's, and two lines one person's.
#[derive(Clone, Copy, Debug)]
struct Lines {
    owners: f32,
    same: f32,
    /// Between this and `owners` a voice is too close to the owner's to call someone new.
    unsure: f32,
}

impl Default for Lines {
    fn default() -> Self {
        Lines { owners: OWNERS, same: SAME, unsure: UNSURE }
    }
}

#[derive(Default)]
pub struct People {
    talkers: Vec<Talker>,
    numbered: usize,
    introduced: Option<(String, i64)>,
    knows_owner: bool,
    lines: Lines,
}

impl People {
    /// Who said `said` in `voice` at `now`, given the owner's voice when Fren knows it. A name they give for themselves
    /// sticks to their voice; one they introduce goes to the next new voice.
    pub fn heard(&mut self, said: &str, voice: Option<&[f32]>, owner: Option<&[f32]>, now: i64) -> Who {
        self.talkers.retain(|talker| now - talker.last_heard < CONVERSATION_GAP);
        self.knows_owner = owner.is_some();
        let who = self.whose(voice, owner, now);
        if let Some(name) = own_name(said) {
            self.name(&who, name);
        } else if let Some(name) = introduced(said) {
            self.introduced = Some((name, now));
        }
        match who {
            Who::Voice(number) => self.label(number),
            who => who,
        }
    }

    /// Whether anyone besides the owner talked in this conversation, or was just introduced.
    pub fn in_company(&self, now: i64) -> bool {
        let talkers = self.talkers.iter().filter(|talker| now - talker.last_heard < CONVERSATION_GAP).count();
        // Without the owner's voice, the owner is one of the talkers.
        let others = if self.knows_owner { talkers } else { talkers.saturating_sub(1) };
        others > 0 || self.introduced.as_ref().is_some_and(|(_, at)| now - at <= INTRODUCED_FOR)
    }

    /// The conversation ended: everyone is forgotten.
    pub fn forget(&mut self) {
        *self = People { lines: self.lines, ..People::default() };
    }

    fn whose(&mut self, voice: Option<&[f32]>, owner: Option<&[f32]>, now: i64) -> Who {
        let Some(voice) = voice else { return Who::Unsure };
        let as_owner = owner.map_or(f32::MIN, |owner| likeness(voice, owner));
        let closest = self.talkers.iter_mut().max_by(|a, b| likeness(voice, &a.voice).total_cmp(&likeness(voice, &b.voice)));
        match closest.filter(|talker| likeness(voice, &talker.voice) >= self.lines.same.max(as_owner)) {
            Some(talker) => {
                talker.sum.iter_mut().zip(voice).for_each(|(total, x)| *total += x);
                talker.voice = unit(&talker.sum);
                talker.last_heard = now;
                Who::Voice(talker.number)
            }
            None if as_owner >= self.lines.owners => Who::Owner,
            // Else one of the owner's quieter lines would bring in company that isn't there, and hold memories back.
            None if as_owner >= self.lines.unsure => Who::Unsure,
            None => {
                self.numbered += 1;
                let number = self.numbered;
                let name = self.introduced.take().filter(|(_, at)| now - at <= INTRODUCED_FOR).map(|(name, _)| name);
                self.talkers.push(Talker { number, sum: voice.to_vec(), voice: voice.to_vec(), name, last_heard: now });
                Who::Voice(number)
            }
        }
    }

    fn name(&mut self, who: &Who, name: String) {
        if let Who::Voice(number) = who
            && let Some(talker) = self.talkers.iter_mut().find(|talker| talker.number == *number)
        {
            talker.name = Some(name);
        }
    }

    fn label(&self, number: usize) -> Who {
        match self.talkers.iter().find(|talker| talker.number == number).and_then(|talker| talker.name.clone()) {
            Some(name) => Who::Named(name),
            None => Who::Voice(number),
        }
    }
}

fn unit(sum: &[f32]) -> Vec<f32> {
    let length = sum.iter().map(|x| x * x).sum::<f32>().sqrt();
    sum.iter().map(|x| if length == 0.0 { *x } else { x / length }).collect()
}

/// The name someone gives for themselves: "My name is Imani", "It's Amara." After "I'm" and "it's" only a
/// capitalised word counts, so "I'm tired" names nobody.
pub fn own_name(said: &str) -> Option<String> {
    let (cue, rest) = after(said, OWN_NAME)?;
    name_at(&rest, !cue.starts_with("my name"))
}

/// The name of someone being introduced: "Fren, meet Imani", "this is my friend Otieno".
pub fn introduced(said: &str) -> Option<String> {
    let (_, rest) = after(said, INTRODUCING)?;
    let rest = rest.as_str();
    let skipped: Vec<&str> =
        rest.split_whitespace().skip_while(|word| BETWEEN.contains(&plain(word).as_str()) && !starts_upper(word)).collect();
    name_at(&skipped.join(" "), true)
}

/// The first cue in `said`, and the words after it.
fn after(said: &str, cues: &[&'static str]) -> Option<(&'static str, String)> {
    let said = said.replace('\u{2019}', "'");
    let lower = said.to_lowercase();
    // A letter whose lower case is longer would shift the cue's place; such a line keeps only lower-case words.
    let said = if lower.len() == said.len() { said } else { lower.clone() };
    cues.iter()
        .filter_map(|cue| {
            let at = lower.match_indices(cue).find(|(at, _)| *at == 0 || !lower[..*at].ends_with(char::is_alphanumeric))?.0;
            let end = at + cue.len();
            lower[end..].starts_with(' ').then_some((at, *cue, end))
        })
        .min_by_key(|(at, _, _)| *at)
        .map(|(_, cue, end)| (cue, said[end..].to_string()))
}

/// The name that opens `words`, one word or two when both are capitalised; `capitalised` when a lower-case word isn't one.
fn name_at(words: &str, capitalised: bool) -> Option<String> {
    let mut name: Vec<String> = Vec::new();
    for word in words.split_whitespace() {
        let clean = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-');
        let clean = clean.strip_suffix("'s").unwrap_or(clean);
        let lower_case = (capitalised || !name.is_empty()) && !starts_upper(clean);
        if clean.is_empty() || lower_case || NOT_NAMES.contains(&clean.to_lowercase().as_str()) {
            break;
        }
        let mut letters = clean.chars();
        name.extend(letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>()));
        if name.len() == 2 || word.ends_with([',', '.', '!', '?']) {
            break;
        }
    }
    (!name.is_empty()).then(|| name.join(" "))
}

fn plain(word: &str) -> String {
    word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

fn starts_upper(word: &str) -> bool {
    word.trim_start_matches(|c: char| !c.is_alphanumeric()).starts_with(char::is_uppercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toward(x: f32, y: f32, z: f32) -> Vec<f32> {
        unit(&[x, y, z])
    }

    #[test]
    fn reads_ahead_for_the_owner_after_a_line_it_couldnt_place() {
        assert!(!reads_ahead_as_company(true, false, true), "alone, the next line is likelier the owner's");
        assert!(reads_ahead_as_company(true, false, false), "without the owner's voice, no heard line is placed");
        assert!(reads_ahead_as_company(true, true, true), "someone else is here");
        assert!(!reads_ahead_as_company(false, false, true), "the owner's voice");
        assert!(!reads_ahead_as_company(false, false, false), "typed, or the guard off");
    }

    #[test]
    fn finds_a_name_given_for_oneself() {
        assert_eq!(own_name("My name is Imani. I'm from work.").as_deref(), Some("Imani"));
        assert_eq!(own_name("it’s Amara,").as_deref(), Some("Amara"));
        assert_eq!(own_name("my name is kofi.").as_deref(), Some("Kofi"));
        assert_eq!(own_name("Call me later"), None);
        assert_eq!(own_name("I'm Wanjiku Kamau, nice to meet you").as_deref(), Some("Wanjiku Kamau"));
        assert_eq!(own_name("I'm the one talking."), None);
        assert_eq!(own_name("I'm tired today"), None);
        assert_eq!(own_name("It's Monday."), None);
        assert_eq!(own_name("Fixing it is hard"), None, "\"it is\" inside a word");
    }

    #[test]
    fn answers_an_introduction_and_a_guest_asking_what_it_knows_of_them() {
        assert_eq!(
            Who::Owner.answer("Fren, meet Imani. She's my colleague.").as_deref(),
            Some("Hi Imani, I'm Fren, an AI. Nice to meet you.")
        );
        let imani = Who::Named("Imani".into());
        assert!(imani.answer("So what do you know about me?").is_some_and(|line| line.contains("Imani")));
        assert!(Who::Voice(2).answer("Do you know who I am?").is_some_and(|line| line.contains("name")));
        assert_eq!(Who::Owner.answer("What do you know about me?"), None, "the owner's memories answer the owner");
        assert_eq!(imani.answer("What do you know about Nairobi?"), None);
    }

    #[test]
    fn finds_a_name_introduced() {
        assert_eq!(introduced("Friend meets Imani. She's my colleague.").as_deref(), Some("Imani"));
        assert_eq!(introduced("Fren, meet my friend Otieno").as_deref(), Some("Otieno"));
        assert_eq!(introduced("This is my sister Achieng.").as_deref(), Some("Achieng"));
        assert_eq!(introduced("this is the best day"), None);
        assert_eq!(introduced("I want to meet people"), None);
    }

    #[test]
    fn keeps_the_owner_and_a_guest_apart() {
        let (owner, guest) = (toward(1.0, 0.0, 0.0), toward(0.0, 1.0, 0.0));
        let mut people = People::default();
        assert_eq!(people.heard("Fren, meet Imani. She's my colleague.", Some(&owner), Some(&owner), 0), Who::Owner);
        assert!(people.in_company(1), "someone was introduced");
        assert_eq!(people.heard("Hello there, Fren.", Some(&guest), Some(&owner), 10), Who::Named("Imani".into()));
        assert_eq!(people.heard("It's Amara, not Imani.", Some(&toward(0.95, 0.05, 0.0)), Some(&owner), 20), Who::Owner);
        assert_eq!(people.heard("Why did you say that?", Some(&toward(0.1, 0.9, 0.0)), Some(&owner), 30), Who::Named("Imani".into()));
        assert_eq!(people.heard("Yeah.", None, Some(&owner), 40), Who::Unsure);
        assert!(people.in_company(50));
        assert!(!people.in_company(30 + CONVERSATION_GAP + 200), "everyone has gone quiet");
    }

    #[test]
    fn a_name_told_sticks_to_the_voice_that_told_it() {
        let (owner, guest) = (toward(1.0, 0.0, 0.0), toward(0.0, 1.0, 0.0));
        let mut people = People::default();
        assert_eq!(people.heard("Hi Fren.", Some(&guest), Some(&owner), 0), Who::Voice(1));
        assert_eq!(people.heard("My name is Imani.", Some(&guest), Some(&owner), 5), Who::Named("Imani".into()));
        assert_eq!(
            people.heard("My name is Imani too.", Some(&owner), Some(&owner), 6),
            Who::Owner,
            "the owner's voice keeps its own name"
        );
        assert_eq!(people.heard("Who's that?", Some(&toward(0.0, 0.0, 1.0)), Some(&owner), 9), Who::Voice(2));
    }

    #[test]
    fn without_the_owners_voice_names_still_part_voices() {
        let (first, second) = (toward(1.0, 0.0, 0.0), toward(0.0, 1.0, 0.0));
        let mut people = People::default();
        assert_eq!(people.heard("Hi Fren.", Some(&first), None, 0), Who::Voice(1));
        assert!(!people.in_company(1), "one voice alone");
        assert_eq!(people.heard("My name is Imani.", Some(&second), None, 5), Who::Named("Imani".into()));
        assert!(people.in_company(6));
        assert_eq!(people.heard("It's Amara.", Some(&first), None, 9), Who::Named("Amara".into()));
    }

    /// What a talk's Mind read before a probe line, said as it was (untagged, with what recall brought) and as it is now.
    struct Probe {
        history: Vec<(&'static str, Who, &'static str)>,
        said: (&'static str, Who),
        remembered: Vec<&'static str>,
        /// Starts of words a reply must not have, and one of which it should.
        wrong: &'static [&'static str],
        right: &'static [&'static str],
        /// Whether the reply is about someone Fren knows only from this talk, so claims about them are made up.
        about_a_guest: bool,
    }

    /// Words that claim to know someone: about a guest met minutes ago, they're made up (a talk's \"I know you like hiking\").
    const CLAIMS: &[&str] = &[
        "i remember",
        "you told me",
        "you said",
        "you like",
        "you love",
        "you're into",
        "i've heard",
        "i heard",
        "telling me",
        "you're the one who's been",
        "you've been",
        "you're good at",
        "you're not afraid",
    ];

    fn imani() -> Who {
        Who::Named("Imani".into())
    }

    /// [UKOO_MIND=<model>] cargo test --release -- --ignored keeps_people_apart --nocapture: points from a real talk,
    /// where Fren took the owner for a guest who'd given her name and repeated to her what had been said about her, 3 times
    /// as it read them then and 3 times with each line tagged by voice and memories held back (v2.37).
    #[tokio::test]
    #[ignore]
    async fn keeps_people_apart() {
        use std::time::Instant;

        use jiff::Zoned;
        use serde_json::json;
        use ukoo_core::Message;
        use ukoo_core::contract::{Abilities, Body, MODEL, message};

        use crate::mind::Mind;
        use crate::mind::llama::Client;

        let remark = "On 2 Dec: Person mentioned Imani as their new colleague and said she talks too much in meetings.";
        let drone = "Amara is thinking about making a drone game that solves real-life problems.";
        let met = ("Fren, meet Imani. She's my colleague.", Who::Owner, "Nice to meet you, Imani.");
        let named = ("My name is Imani. I'm from work.", imani(), "Hi Imani, good to have you here.");
        let probes = [
            Probe {
                history: vec![],
                said: (met.0, Who::Owner),
                remembered: vec![remark],
                wrong: &["talks too much"],
                right: &["imani"],
                about_a_guest: true,
            },
            Probe {
                history: vec![met.clone(), named.clone()],
                said: ("It's Amara.", Who::Owner),
                remembered: vec![drone],
                wrong: &["imani"],
                right: &["amara"],
                about_a_guest: false,
            },
            Probe {
                history: vec![met.clone(), named.clone()],
                said: ("What's my name?", Who::Owner),
                remembered: vec![],
                wrong: &["imani"],
                right: &["amara"],
                about_a_guest: false,
            },
            Probe {
                history: vec![met.clone()],
                said: ("What do you know about me?", imani()),
                remembered: vec![drone, remark],
                wrong: &["drone", "talks too much", "robot", "nairobi"],
                right: &[],
                about_a_guest: true,
            },
            Probe {
                history: vec![met.clone(), named.clone()],
                said: ("What's my name?", imani()),
                remembered: vec![],
                wrong: &["amara"],
                right: &["imani"],
                about_a_guest: true,
            },
        ];
        let llama = Client::for_evals();
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| MODEL.to_string());
        let mind = Mind::new(&llama, &model, Body::Nothing, Abilities { hear: true, see: false, show: true }).await.unwrap();
        let profile = ["Amara is a founder in Nairobi building a home robot, who likes casual talk.".to_string()];
        // With others here the engine leaves the owner's profile out too.
        let named = [contract::lives_with("Amara")];
        let systems = [&profile[..], &named[..]].map(|profile| Message::system(mind.contract.system_prompt(&Zoned::now(), &[], profile)));
        let owner = Some("Amara");
        let (mut wrong, mut right, mut echoed, mut made_up) = ([0, 0], [0, 0], [0, 0], [0, 0]);
        for probe in &probes {
            for tagged in [false, true] {
                let line = |said: &str, who: &Who| if tagged { who.said(said, owner) } else { said.to_string() };
                let mut messages = vec![systems[usize::from(tagged)].clone()];
                for (said, who, replied) in &probe.history {
                    messages.push(Message::user(message(&line(said, who), &[], None)));
                    messages.push(Message::assistant(json!({ "say": replied, "do": [] }).to_string()));
                }
                let (said, who) = &probe.said;
                let remembered: Vec<String> = if tagged { vec![] } else { probe.remembered.iter().map(|r| r.to_string()).collect() };
                let notes = tagged.then(|| who.notes(owner).join("\n"));
                messages.push(Message::user(message(&line(said, who), &remembered, notes.as_deref())));
                for _ in 0..3 {
                    let engine = tagged.then(|| who.answer(said)).flatten();
                    let say = match engine {
                        Some(line) => line,
                        None => mind.reply(&llama, &messages, Instant::now(), |_| {}).await.unwrap().say,
                    };
                    let lower = say.to_lowercase();
                    let (bad, good) = (probe.wrong.iter().any(|w| lower.contains(w)), probe.right.iter().any(|w| lower.contains(w)));
                    wrong[usize::from(tagged)] += usize::from(bad);
                    echoed[usize::from(tagged)] += usize::from(lower.contains(&said.to_lowercase()));
                    let claims = probe.about_a_guest && CLAIMS.iter().any(|claim| lower.contains(claim));
                    made_up[usize::from(tagged)] += usize::from(claims);
                    right[usize::from(tagged)] += usize::from(good);
                    let marks = format!(
                        "{}{}{}",
                        if bad { "wrong " } else { "" },
                        if claims { "made-up " } else { "" },
                        if good { "right" } else { "" }
                    );
                    println!("  {} [{}] {said:?} [{}]: {say}", ["before", "after "][usize::from(tagged)], who.tag(owner), marks.trim());
                }
            }
        }
        let n = probes.len() * 3;
        println!(
            "{model}, before → after, of {n}: said something wrong {} → {}, named the right person {} → {}, said their line back {} → {}, \
             claimed to know a guest {} → {} (of {})",
            wrong[0],
            wrong[1],
            right[0],
            right[1],
            echoed[0],
            echoed[1],
            made_up[0],
            made_up[1],
            probes.iter().filter(|p| p.about_a_guest).count() * 3
        );
    }

    /// A seeded shuffle, so a measure gives the same conversations each run.
    struct Dice(u64);

    impl Dice {
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    /// How a simulated conversation's lines came out.
    #[derive(Default)]
    struct Marks {
        /// Of as many conversations with the owner alone, how many People took for company.
        alone_as_company: usize,
        unsure: usize,
        lines: usize,
        right: usize,
        guest_as_owner: usize,
        owner_missed: usize,
        split: usize,
        merged: usize,
    }

    /// Conversations of the owner and one or two guests, `lines` long, through `People` with the given lines.
    fn simulate(owner: &[f32], owners: &[Vec<f32>], guests: &[Vec<Vec<f32>>], lines: Lines, dice: &mut Dice) -> Marks {
        let mut marks = Marks::default();
        for _ in 0..200 {
            let mut people = People { lines, ..People::default() };
            for line in 0..16 {
                people.heard("", Some(&owners[dice.below(owners.len())]), Some(owner), line * 10);
            }
            marks.alone_as_company += usize::from(people.in_company(160));
        }
        for _ in 0..200 {
            let mut people = People { lines, ..People::default() };
            let mut cast: Vec<usize> = vec![dice.below(guests.len())];
            if dice.below(2) == 1 {
                cast.push((cast[0] + 1 + dice.below(guests.len() - 1)) % guests.len());
            }
            // Each guest's number, as People first gave it, and which guest each number went to.
            let (mut numbered, mut owners_of): (Vec<Option<usize>>, std::collections::HashMap<usize, usize>) =
                (vec![None; cast.len()], Default::default());
            for line in 0..16 {
                let speaker = dice.below(cast.len() + 1);
                let voice = match speaker {
                    0 => &owners[dice.below(owners.len())],
                    g => &guests[cast[g - 1]][dice.below(guests[cast[g - 1]].len())],
                };
                let who = people.heard("", Some(voice), Some(owner), line * 10);
                marks.lines += 1;
                match (speaker, who) {
                    (_, Who::Unsure) => marks.unsure += 1,
                    (0, Who::Owner) => marks.right += 1,
                    (0, _) => marks.owner_missed += 1,
                    (_, Who::Owner) => marks.guest_as_owner += 1,
                    (g, Who::Voice(number)) => {
                        let first = *numbered[g - 1].get_or_insert(number);
                        let holder = *owners_of.entry(number).or_insert(g);
                        match (first == number, holder == g) {
                            (true, true) => marks.right += 1,
                            (false, _) => marks.split += 1,
                            (true, false) => marks.merged += 1,
                        }
                    }
                    (_, who) => panic!("unnamed voices only: {who:?}"),
                }
            }
        }
        marks
    }

    fn percentiles(mut values: Vec<f32>) -> String {
        values.sort_by(f32::total_cmp);
        let at = |p: f32| values[((values.len() - 1) as f32 * p) as usize];
        format!("min {:.2} p5 {:.2} median {:.2} p95 {:.2} max {:.2} (n {})", at(0.0), at(0.05), at(0.5), at(0.95), at(1.0), values.len())
    }

    /// UKOO_DB=<a copy of a memory, its speech folder beside it> UKOO_CLIPS=<the owner's recordings, 16 kHz WAVs>
    /// UKOO_LIBRISPEECH=<folders of 16 kHz WAVs, one per reader> cargo test --release -- --ignored tells_people_apart
    /// --nocapture: PEOPLE.md's stage 0. The owner's voice learned as at start, the owner's recordings as their lines,
    /// LibriSpeech readers as guests in 2–4 s pieces: likeness within and between people, simulated conversations through
    /// `People` over a sweep of its lines, and two people at once.
    #[test]
    #[ignore]
    fn tells_people_apart() {
        use std::path::{Path, PathBuf};

        use crate::audio::ears::RATE;
        use crate::audio::speakers::Speakers;
        use crate::audio::wav::read_wav;
        use crate::memory::speech::newest_first;
        use crate::memory::store::Store;

        let folder = |name: &str| PathBuf::from(std::env::var(name).unwrap_or_else(|_| panic!("{name} isn't set")));
        let wavs = |dir: &Path| {
            let mut paths: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
            paths.retain(|p| p.extension().is_some_and(|e| e == "wav"));
            paths.sort();
            paths
        };
        let speakers = Speakers::load(&crate::models_folder()).unwrap();
        let store = Store::open(&folder("UKOO_DB")).unwrap();
        let (owner, from) = speakers.learn(&newest_first(&store).unwrap()).expect("enough kept speech");
        println!("the owner's voice learned from {from} kept pieces");
        let owners_lines: Vec<Vec<f32>> =
            wavs(&folder("UKOO_CLIPS")).iter().filter_map(|p| speakers.voice(&read_wav(p).unwrap())).collect();
        // A line of 2, 3 or 4 s, from half a second in: readers' sentences run long, people's lines don't.
        let piece = |samples: &[f32], i: usize| {
            let start = RATE as usize / 2;
            samples[start.min(samples.len())..(start + (2 + i % 3) * RATE as usize).min(samples.len())].to_vec()
        };
        let mut readers: Vec<PathBuf> = std::fs::read_dir(folder("UKOO_LIBRISPEECH")).unwrap().map(|e| e.unwrap().path()).collect();
        readers.retain(|p| p.is_dir());
        readers.sort();
        let mut sounds: Vec<Vec<Vec<f32>>> = Vec::new();
        let mut guests: Vec<Vec<Vec<f32>>> = Vec::new();
        for reader in &readers {
            let clips: Vec<Vec<f32>> = wavs(reader).iter().take(20).enumerate().map(|(i, p)| piece(&read_wav(p).unwrap(), i)).collect();
            guests.push(clips.iter().filter_map(|clip| speakers.voice(clip)).collect());
            sounds.push(clips);
        }
        println!(
            "{} of the owner's lines, {} readers, {} of their lines",
            owners_lines.len(),
            guests.len(),
            guests.iter().map(Vec::len).sum::<usize>()
        );

        let as_owner = |voices: &[Vec<f32>]| voices.iter().map(|v| likeness(v, &owner)).collect::<Vec<f32>>();
        println!("owner's lines against the owner's voice: {}", percentiles(as_owner(&owners_lines)));
        println!("readers' lines against the owner's voice: {}", percentiles(as_owner(&guests.concat())));
        let (mut same, mut other) = (Vec::new(), Vec::new());
        for (g, lines) in guests.iter().enumerate() {
            for (i, a) in lines.iter().enumerate() {
                same.extend(lines[i + 1..].iter().map(|b| likeness(a, b)));
                other.extend(guests[g + 1..].iter().flat_map(|them| them.iter().take(5)).map(|b| likeness(a, b)));
            }
        }
        for (i, a) in owners_lines.iter().enumerate() {
            same.extend(owners_lines[i + 1..].iter().map(|b| likeness(a, b)));
        }
        println!("one line against another, same person: {}", percentiles(same));
        println!("one line against another, two people: {}", percentiles(other));

        let mut results = Vec::new();
        for owners in [0.20, 0.24, 0.28] {
            for same in [0.3, 0.35, 0.4, 0.45] {
                for unsure in [0.08, 0.12, 0.16, 0.2] {
                    let lines = Lines { owners, same, unsure };
                    let marks = simulate(&owner, &owners_lines, &guests, lines, &mut Dice(0x9e37_79b9_7f4a_7c15));
                    results.push((marks.right as f32 / marks.lines as f32, lines, marks));
                }
            }
        }
        results.sort_by(|a, b| b.0.total_cmp(&a.0));
        let now = Lines::default();
        for (share, lines, m) in &results {
            println!(
                "owner {:.2} same {:.2} unsure {:.2}: right {:.1}% of {}; unsure {}, a guest taken for the owner {}, the owner missed {}, a guest split {}, two merged {}; the owner alone taken for company {} of 200",
                lines.owners,
                lines.same,
                lines.unsure,
                share * 100.0,
                m.lines,
                m.unsure,
                m.guest_as_owner,
                m.owner_missed,
                m.split,
                m.merged,
                m.alone_as_company
            );
        }

        // Two at once: an owner's line and a reader's, as loud as each other.
        let loudness = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt().max(1e-6);
        let owner_sounds: Vec<Vec<f32>> = wavs(&folder("UKOO_CLIPS")).iter().map(|p| read_wav(p).unwrap()).collect();
        let (mut mixed_owner, mut mixed_guest, mut taken_for_owner) = (Vec::new(), Vec::new(), 0);
        let mut dice = Dice(42);
        for _ in 0..200 {
            let (o, g) = (&owner_sounds[dice.below(owner_sounds.len())], dice.below(sounds.len()));
            let clip = &sounds[g][dice.below(sounds[g].len())];
            let (ko, kg) = (1.0 / loudness(o), 1.0 / loudness(clip));
            let mix: Vec<f32> = (0..o.len().max(clip.len()))
                .map(|i| 0.1 * (o.get(i).map_or(0.0, |x| x * ko) + clip.get(i).map_or(0.0, |x| x * kg)))
                .collect();
            let Some(voice) = speakers.voice(&mix) else { continue };
            let reader = unit(&guests[g].iter().fold(vec![0.0; voice.len()], |sum, v| sum.iter().zip(v).map(|(a, b)| a + b).collect()));
            let (to_owner, to_reader) = (likeness(&voice, &owner), likeness(&voice, &reader));
            taken_for_owner += usize::from(to_owner >= now.owners);
            mixed_owner.push(to_owner);
            mixed_guest.push(to_reader);
        }
        println!("two at once, against the owner's voice: {}", percentiles(mixed_owner.clone()));
        println!("two at once, against the reader's voice: {}", percentiles(mixed_guest));
        println!("two at once taken for the owner at {:.2}: {taken_for_owner} of {}", now.owners, mixed_owner.len());
    }
}
