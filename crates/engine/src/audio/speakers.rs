//! Whose voice it is. Fren learns its owner's voice from the speech it keeps, and takes replies only from that voice
//! or one that has talked to it, so a TV or a video can't hold a conversation with it. The README has the numbers.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use sherpa_onnx::{SpeakerEmbeddingExtractor, SpeakerEmbeddingExtractorConfig};

use crate::audio::ears::RATE;
use crate::memory::speech::{Judge, Kept};
use crate::memory::store::CONVERSATION_GAP;

/// NVIDIA's TitaNet small, through sherpa-onnx.
pub const MODEL: &str = "diarization/embedding/nemo_en_titanet_small.onnx";
// Seconds. Shorter, the owner's own "Thank you." scored as low as a stranger.
const SHORTEST: f32 = 2.0;
// Seconds. A voice is clear well before this; the rest only costs time.
const LONGEST: f32 = 8.0;
// Under this, a voice isn't one Fren knows.
const LIKE: f32 = 0.2;
// The owner's voice comes from this many pieces of kept speech, the newest.
const LEARN_FROM: usize = 100;
// The owner's is the voice heard across conversations: a talk on a TV, all in one, made up half the newest pieces.
const FROM_EACH: usize = 10;
// With fewer, Fren doesn't claim to know its owner's voice.
const FEWEST: usize = 20;
// Some kept pieces are a guest's or a TV's, so the owner's voice is the mean of the pieces closest to the mean, twice.
const CLOSEST: f32 = 0.6;
// Seconds a voice it doesn't know stays near after it was last heard: longer than the gaps between a song's sung lines.
const NEAR_FOR: i64 = 60;

/// The voice model: how a voice sounds, as numbers.
pub struct Speakers {
    extractor: SpeakerEmbeddingExtractor,
}

impl Speakers {
    pub fn load(models: &Path) -> Result<Speakers> {
        let path = models.join(MODEL);
        ensure!(path.exists(), "the voice model isn't in {}", path.display());
        // The start waits on learning the owner's voice: on 2 threads it outlasted loading the voice and hearing.
        let config =
            SpeakerEmbeddingExtractorConfig { model: Some(path.to_string_lossy().into_owned()), num_threads: 4, ..Default::default() };
        let extractor = SpeakerEmbeddingExtractor::create(&config).context("the voice model didn't load")?;
        Ok(Speakers { extractor })
    }

    /// The voice in `samples`, at 16 kHz, when there's enough of it to tell.
    pub fn voice(&self, samples: &[f32]) -> Option<Vec<f32>> {
        if (samples.len() as f32) < SHORTEST * RATE as f32 {
            return None;
        }
        let stream = self.extractor.create_stream()?;
        stream.accept_waveform(RATE, &samples[..samples.len().min((LONGEST * RATE as f32) as usize)]);
        stream.input_finished();
        self.extractor.is_ready(&stream).then(|| self.extractor.compute(&stream)).flatten().map(unit)
    }

    /// The owner's voice, from kept pieces of speech given newest first, and how many pieces it came from; none until
    /// enough are long enough to tell.
    pub fn learn(&self, pieces: &[Kept]) -> Option<(Vec<f32>, usize)> {
        let lengths: Vec<(i64, f32)> = pieces.iter().map(|piece| (piece.conversation, piece.seconds)).collect();
        let voices: Vec<Vec<f32>> =
            chosen(&lengths).into_iter().filter_map(|i| pieces[i].sound().ok()).filter_map(|samples| self.voice(&samples)).collect();
        owners(&voices).map(|owner| (owner, voices.len()))
    }
}

/// A judge of whether a line is in the owner's voice, learned from `pieces` as at the start; none without the voice
/// model or enough kept speech to know the voice.
pub fn owners_lines(pieces: &[Kept]) -> Option<Judge> {
    let speakers = Speakers::load(&crate::models_folder()).ok()?;
    let (owner, _) = speakers.learn(pieces)?;
    Some(Box::new(move |samples| speakers.voice(samples).is_some_and(|voice| likeness(&voice, &owner) >= LIKE)))
}

/// Which pieces to learn the owner's voice from, given newest first as their conversation and seconds: long enough to
/// tell, at most FROM_EACH from one conversation and LEARN_FROM in all.
pub(crate) fn chosen(pieces: &[(i64, f32)]) -> Vec<usize> {
    let mut from: HashMap<i64, usize> = HashMap::new();
    let mut chosen = Vec::new();
    for (i, (conversation, seconds)) in pieces.iter().enumerate() {
        let taken = from.entry(*conversation).or_default();
        if chosen.len() < LEARN_FROM && *seconds >= SHORTEST && *taken < FROM_EACH {
            *taken += 1;
            chosen.push(i);
        }
    }
    chosen
}

fn unit(voice: Vec<f32>) -> Vec<f32> {
    let length = voice.iter().map(|x| x * x).sum::<f32>().sqrt();
    if length == 0.0 {
        return voice;
    }
    voice.into_iter().map(|x| x / length).collect()
}

fn mean<'a>(voices: impl IntoIterator<Item = &'a Vec<f32>>) -> Vec<f32> {
    let mut sum: Vec<f32> = Vec::new();
    for voice in voices {
        sum.resize(voice.len(), 0.0);
        sum.iter_mut().zip(voice).for_each(|(total, x)| *total += x);
    }
    unit(sum)
}

/// The setting that holds the owner's voiceprint from the first conversation, as JSON; the memory's encryption seals
/// it, and no sound is kept for it.
pub const PRINT: &str = "owner_voice";
// The fewest lines a voiceprint is made from.
const FEWEST_LINES: usize = 2;

/// The owner's voiceprint from a few lines they said; none from fewer than two.
pub fn print_of(voices: &[Vec<f32>]) -> Option<Vec<f32>> {
    (voices.len() >= FEWEST_LINES).then(|| mean(voices))
}

/// The voiceprint kept from the first conversation, if any.
pub fn kept_print(store: &crate::memory::store::Store) -> anyhow::Result<Option<Vec<f32>>> {
    Ok(store.setting(PRINT)?.and_then(|print| serde_json::from_str(&print).ok()))
}

/// How alike two voices are: 1 the same, 0 unrelated.
pub(crate) fn likeness(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// The owner's voice, from pieces that are mostly theirs; none from too few.
fn owners(voices: &[Vec<f32>]) -> Option<Vec<f32>> {
    if voices.len() < FEWEST {
        return None;
    }
    let mut owner = mean(voices);
    for _ in 0..2 {
        let mut closest: Vec<&Vec<f32>> = voices.iter().collect();
        closest.sort_by(|a, b| likeness(b, &owner).total_cmp(&likeness(a, &owner)));
        closest.truncate((voices.len() as f32 * CLOSEST).ceil() as usize);
        owner = mean(closest);
    }
    Some(owner)
}

/// Whose a piece of speech is, as far as Fren can tell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Whose {
    /// The owner's, or a guest's who has talked to Fren lately.
    Known,
    /// Someone else's: a TV, a video, or a guest who hasn't said "Fren".
    Stranger,
    /// Too short to tell, or Fren doesn't know its owner's voice yet.
    Unsure,
}

struct Guest {
    sum: Vec<f32>,
    voice: Vec<f32>,
    last_heard: i64,
}

/// The voices Fren takes replies from: its owner's, and those of guests who talked to it within a conversation gap.
#[derive(Default)]
pub struct Voices {
    owner: Option<Vec<f32>>,
    guests: Vec<Guest>,
    /// When a voice it doesn't know, or words it couldn't make out, were last heard, in seconds.
    stranger_heard: Option<i64>,
}

impl Voices {
    pub fn new(owner: Option<Vec<f32>>) -> Voices {
        Voices { owner, ..Voices::default() }
    }

    pub fn owner(&self) -> Option<&[f32]> {
        self.owner.as_deref()
    }

    /// Whether `voice` is the owner's; none before Fren knows theirs.
    pub fn is_owners(&self, voice: &[f32]) -> Option<bool> {
        Some(likeness(voice, self.owner.as_ref()?) >= LIKE)
    }

    /// How like the closest voice Fren knows `voice` is at `now`, in seconds; none before it knows its owner's.
    pub fn likeness(&self, voice: &[f32], now: i64) -> Option<f32> {
        let owner = likeness(voice, self.owner.as_ref()?);
        let guests = self.guests.iter().filter(|guest| now - guest.last_heard < CONVERSATION_GAP);
        Some(guests.map(|guest| likeness(voice, &guest.voice)).fold(owner, f32::max))
    }

    pub fn whose(&self, voice: Option<&[f32]>, now: i64) -> Whose {
        match voice.and_then(|voice| self.likeness(voice, now)) {
            None => Whose::Unsure,
            Some(like) if like >= LIKE => Whose::Known,
            Some(_) => Whose::Stranger,
        }
    }

    /// Whose a piece heard at `now` is, remembering when a voice it doesn't know was heard. Fren's own voice heard back
    /// isn't someone else's.
    pub fn heard(&mut self, voice: Option<&[f32]>, own_voice: bool, now: i64) -> Whose {
        let whose = self.whose(voice, now);
        if whose == Whose::Stranger && !own_voice {
            self.stranger_heard = Some(now);
        }
        whose
    }

    /// Words it couldn't make out were dropped at `now`: a song's or someone else's, whatever the voice.
    pub fn unclear_heard(&mut self, now: i64) {
        self.stranger_heard = Some(now);
    }

    /// Whether a voice it doesn't know, a song's, a TV's or someone else's, was heard lately.
    pub fn strangers_near(&self, now: i64) -> bool {
        self.stranger_heard.is_some_and(|at| now - at < NEAR_FOR)
    }

    /// Someone talked to Fren at `now`: a voice that isn't the owner's counts as a guest's from then on.
    pub fn talked(&mut self, voice: &[f32], now: i64) {
        let Some(owner) = &self.owner else { return };
        if likeness(voice, owner) >= LIKE {
            return;
        }
        self.guests.retain(|guest| now - guest.last_heard < CONVERSATION_GAP);
        let closest = self.guests.iter_mut().max_by(|a, b| likeness(voice, &a.voice).total_cmp(&likeness(voice, &b.voice)));
        match closest.filter(|guest| likeness(voice, &guest.voice) >= LIKE) {
            Some(guest) => {
                guest.sum.iter_mut().zip(voice).for_each(|(total, x)| *total += x);
                guest.voice = unit(guest.sum.clone());
                guest.last_heard = now;
            }
            None => self.guests.push(Guest { sum: voice.to_vec(), voice: voice.to_vec(), last_heard: now }),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Instant;

    use super::*;

    fn toward(x: f32, y: f32, z: f32) -> Vec<f32> {
        unit(vec![x, y, z])
    }

    #[test]
    fn a_print_needs_two_lines_and_is_their_mean() {
        assert_eq!(print_of(&[vec![1.0, 0.0]]), None);
        let print = print_of(&[vec![1.0, 0.0], vec![0.0, 1.0]]).unwrap();
        assert!((likeness(&print, &print) - 1.0).abs() < 1e-5 && (print[0] - print[1]).abs() < 1e-6, "{print:?}");
    }

    #[test]
    fn learns_the_voice_most_pieces_are_in() {
        let mut pieces: Vec<Vec<f32>> = (0..20).map(|i| toward(1.0, 0.1 * (i % 3) as f32, 0.05 * (i % 2) as f32)).collect();
        pieces.extend((0..10).map(|_| toward(0.0, 1.0, 0.0)));
        let learned = owners(&pieces).unwrap();
        assert!(likeness(&learned, &toward(1.0, 0.0, 0.0)) > 0.95, "a third of the pieces a TV's");
        assert!(owners(&pieces[..FEWEST - 1]).is_none());
    }

    #[test]
    fn learns_from_many_conversations_not_one_long_one() {
        let mut pieces: Vec<(i64, f32)> = (0..60).map(|_| (36, 5.0)).collect();
        pieces.extend((0..30).map(|i| (44 - i / 5, if i % 4 == 0 { 1.5 } else { 3.0 })));
        let chosen = chosen(&pieces);
        assert_eq!(chosen.iter().filter(|&&i| pieces[i].0 == 36).count(), FROM_EACH, "a talk on a TV, all one conversation");
        assert!(chosen.iter().all(|&i| pieces[i].1 >= SHORTEST), "too short to tell");
        assert_eq!(chosen.len(), FROM_EACH + 22);
        let many: Vec<(i64, f32)> = (0..500).map(|i| (i / 3, 4.0)).collect();
        assert_eq!(super::chosen(&many).len(), LEARN_FROM);
    }

    #[test]
    fn knows_the_owner_and_guests_who_talked_to_it() {
        let (owner, tv, guest) = (toward(1.0, 0.0, 0.0), toward(0.0, 1.0, 0.0), toward(0.0, 0.0, 1.0));
        assert_eq!(Voices::default().whose(Some(&owner), 0), Whose::Unsure, "before it knows its owner's voice");
        let mut voices = Voices::new(Some(owner.clone()));
        assert_eq!(voices.whose(None, 0), Whose::Unsure, "too short to tell");
        assert_eq!(voices.whose(Some(&toward(1.0, 0.3, 0.0)), 0), Whose::Known);
        assert_eq!(voices.whose(Some(&tv), 0), Whose::Stranger);
        voices.talked(&guest, 100);
        assert_eq!(voices.whose(Some(&toward(0.1, 0.0, 1.0)), 200), Whose::Known, "a guest who said its name");
        assert_eq!(voices.whose(Some(&tv), 200), Whose::Stranger);
        assert_eq!(voices.whose(Some(&guest), 100 + CONVERSATION_GAP), Whose::Stranger, "not heard for a conversation gap");
        voices.talked(&owner, 300);
        assert_eq!(voices.guests.len(), 1, "the owner is never a guest");
    }

    #[test]
    fn knows_when_a_voice_it_doesnt_know_is_near() {
        let (owner, singer) = (toward(1.0, 0.0, 0.0), toward(0.0, 1.0, 0.0));
        let mut voices = Voices::new(Some(owner.clone()));
        assert_eq!(voices.heard(Some(&owner), false, 0), Whose::Known);
        assert_eq!(voices.heard(None, false, 5), Whose::Unsure);
        assert!(!voices.strangers_near(5));
        assert_eq!(voices.heard(Some(&singer), true, 10), Whose::Stranger);
        assert!(!voices.strangers_near(10), "its own voice heard back");
        voices.heard(Some(&singer), false, 20);
        assert!(voices.strangers_near(20 + NEAR_FOR - 1));
        assert!(!voices.strangers_near(20 + NEAR_FOR), "quiet for a minute");
        let mut unsure = Voices::default();
        assert_eq!(unsure.heard(Some(&singer), false, 30), Whose::Unsure);
        assert!(!unsure.strangers_near(30), "before it knows its owner's voice, nobody is a stranger");
        unsure.unclear_heard(40);
        assert!(unsure.strangers_near(40 + NEAR_FOR - 1), "words it couldn't make out, whoever's they were");
        assert!(!unsure.strangers_near(40 + NEAR_FOR));
    }

    /// UKOO_DB=<a copy of a memory, its speech folder beside it> cargo test --release -- --ignored tells_the_owner_from_the_room
    /// --nocapture: every kept piece of speech, judged as Fren would judge it now, with the owner's voice learned as at
    /// start, from the newest pieces, and, fairer, learned without the piece's own conversation
    #[test]
    #[ignore]
    fn tells_the_owner_from_the_room() {
        let speakers = Speakers::load(&crate::models_folder()).unwrap();
        let store = crate::memory::store::Store::open(Path::new(&std::env::var("UKOO_DB").expect("UKOO_DB: a copy of a memory"))).unwrap();
        let newest = crate::memory::speech::newest_first(&store).unwrap();
        let started = Instant::now();
        let (owner, from) = speakers.learn(&newest).expect("enough kept speech");
        println!("learned from {from} pieces in {} ms", started.elapsed().as_millis());
        let now = Voices::new(Some(owner));
        let (mut voiced, mut took) = (Vec::new(), Vec::new());
        for piece in &newest {
            let samples = piece.sound().unwrap();
            let started = Instant::now();
            if let Some(voice) = speakers.voice(&samples) {
                took.push(started.elapsed().as_millis());
                voiced.push((piece.conversation, piece.turn, samples.len() as f32 / RATE as f32, voice));
            }
        }
        took.sort();
        println!("{} of {} pieces long enough to tell, {} ms each (median)", voiced.len(), newest.len(), took[took.len() / 2]);
        let mut strangers: BTreeMap<i64, (usize, usize, usize, f32, f32)> = BTreeMap::new();
        let mut known = Vec::new();
        for (conversation, turn, seconds, voice) in &voiced {
            let others: Vec<_> = voiced.iter().filter(|other| other.0 != *conversation).collect();
            let lengths: Vec<(i64, f32)> = others.iter().map(|other| (other.0, other.2)).collect();
            let fair = Voices::new(owners(&chosen(&lengths).into_iter().map(|i| others[i].3.clone()).collect::<Vec<_>>()));
            let (as_now, as_fair) = (now.likeness(voice, 0).unwrap(), fair.likeness(voice, 0).unwrap());
            let counts = strangers.entry(*conversation).or_insert((0, 0, 0, f32::MAX, f32::MIN));
            counts.0 += 1;
            counts.1 += usize::from(as_now < LIKE);
            counts.2 += usize::from(as_fair < LIKE);
            (counts.3, counts.4) = (counts.3.min(as_now), counts.4.max(as_now));
            if as_now >= LIKE {
                known.push((as_now, *conversation, *turn, *seconds));
            }
            if as_now < LIKE || as_fair < LIKE {
                println!(
                    "stranger: c{conversation} t{turn} {seconds:.1} s: {as_now:.2} as learned now, {as_fair:.2} without its conversation"
                );
            }
        }
        known.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (like, conversation, turn, seconds) in known.iter().take(8) {
            println!("closest call: c{conversation} t{turn} {seconds:.1} s known at {like:.2}");
        }
        for (conversation, (pieces, as_now, as_fair, lowest, highest)) in strangers {
            println!(
                "c{conversation}: {pieces} pieces, likeness {lowest:.2} to {highest:.2}; strangers {as_now} as learned now, {as_fair} without its conversation"
            );
        }
    }
}
