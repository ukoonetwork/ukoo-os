//! Fren's voice: Kokoro v1.0 (hexgrad, Apache-2.0) run straight on ONNX Runtime. A clause's words become sounds
//! (`ukoo_core::phonemes`, from Kokoro's own dictionary, with the guesser for words it doesn't hold), the sounds become
//! Kokoro's token numbers, and the chosen voice's style for that many tokens shapes how they're said.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use ort::session::Session;
use ort::value::Tensor;
use ukoo_core::phonemes::{self, Lexicon};
use ukoo_core::spelling;

use crate::audio::guess::Guesser;
use crate::audio::onnx;

/// Where Kokoro is in the models folder.
pub const KOKORO: &str = "tts/kokoro-multi-lang-v1_0";
/// Kokoro's English words and how each is said: misaki's dictionaries, the words Fren's voice knows.
pub const LEXICON: &str = "lexicon-us-en.txt";
/// Kokoro's sound, 24,000 samples a second.
pub const RATE: u32 = 24_000;
const STYLE: usize = 256;
// Each voice has a style for every length of clause up to this many tokens.
const LONGEST: usize = 510;
// Quieter than this is a pause, and a pause longer than PAUSE is shortened to SHORTER of itself, as sherpa-onnx did.
const QUIET: f32 = 0.01;
const PAUSE: f32 = 0.2;
const SHORTER: f32 = 0.2;

pub struct Kokoro {
    session: Session,
    tokens: HashMap<char, i64>,
    /// Every voice's styles: speaker, then length, then STYLE numbers.
    styles: Vec<f32>,
    lexicon: Lexicon,
    /// None without its model: a word the dictionary doesn't hold is then said a letter at a time.
    guesser: Option<Guesser>,
}

impl Kokoro {
    /// Kokoro from the models folder (`model` in its folder), on `threads` threads, with the dictionary and the guesser.
    pub fn load(models: &Path, model: &str, threads: usize) -> Result<Kokoro> {
        let dir = models.join(KOKORO);
        let session = onnx::session_on(&dir.join(model), threads).context("Kokoro didn't load")?;
        let tokens = std::fs::read_to_string(dir.join("tokens.txt")).context("Kokoro has no tokens.txt")?;
        let voices = std::fs::read(dir.join("voices.bin")).context("Kokoro has no voices.bin")?;
        if voices.len() % (LONGEST * STYLE * 4) != 0 {
            bail!("voices.bin isn't a whole number of voices");
        }
        let styles = voices.chunks_exact(4).map(|bytes| f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).collect();
        let lexicon = Lexicon::read(&std::fs::read_to_string(dir.join(LEXICON)).context("Kokoro has no English dictionary")?);
        let guesser = Guesser::load(models).ok();
        Ok(Kokoro { session, tokens: token_numbers(&tokens), styles, lexicon, guesser })
    }

    pub fn speakers(&self) -> usize {
        self.styles.len() / (LONGEST * STYLE)
    }

    /// `words` said by `speaker` at `speed` (1 is Kokoro's own pace), as RATE samples, spelled letters one at a time
    /// (`ukoo_core::spelling`).
    pub fn speak(&mut self, words: &str, speaker: usize, speed: f32) -> Result<Vec<f32>> {
        let sounds = self.sounds(&spelling::for_voice(words));
        self.say(&sounds, speaker, speed)
    }

    /// The sounds Kokoro reads for `words`, as written.
    pub fn sounds(&mut self, words: &str) -> String {
        let guesser = &mut self.guesser;
        let mut guess = |word: &str| guesser.as_mut().and_then(|guesser| guesser.sounds(word));
        phonemes::phonemes(words, &self.lexicon, &mut guess)
    }

    /// `sounds` said by `speaker` at `speed`, as RATE samples.
    pub fn say(&mut self, sounds: &str, speaker: usize, speed: f32) -> Result<Vec<f32>> {
        if speaker >= self.speakers() {
            bail!("Kokoro has no speaker {speaker}");
        }
        let mut samples = Vec::new();
        for piece in pieces(&self.numbers(sounds), LONGEST - 1) {
            if piece.is_empty() {
                continue;
            }
            let at = (speaker * LONGEST + piece.len()) * STYLE;
            let style = self.styles[at..at + STYLE].to_vec();
            let mut tokens = Vec::with_capacity(piece.len() + 2);
            tokens.push(0);
            tokens.extend_from_slice(&piece);
            tokens.push(0);
            let outputs = self.session.run(ort::inputs![
                "tokens" => Tensor::from_array(([1usize, tokens.len()], tokens))?,
                "style" => Tensor::from_array(([1usize, STYLE], style))?,
                "speed" => Tensor::from_array(([1usize], vec![speed]))?,
            ])?;
            let (_, audio) = outputs["audio"].try_extract_tensor::<f32>()?;
            samples.extend_from_slice(audio);
        }
        Ok(shorter_pauses(&samples, RATE))
    }

    /// The token number of each of `sounds` Kokoro knows; it has none for the others.
    fn numbers(&self, sounds: &str) -> Vec<i64> {
        sounds.chars().filter_map(|c| self.tokens.get(&c).copied()).collect()
    }
}

/// `tokens.txt` as each sound's number: a sound, a space, its number, on each line. The space's own line starts with it.
fn token_numbers(text: &str) -> HashMap<char, i64> {
    text.lines()
        .filter_map(|line| {
            let (sound, number) = line.rsplit_once(' ')?;
            let mut chars = sound.chars();
            let sound = match (chars.next(), chars.next()) {
                (Some(c), None) => c,
                (None, None) => ' ',
                _ => return None,
            };
            Some((sound, number.trim().parse().ok()?))
        })
        .collect()
}

/// Tokens cut into pieces of at most `most`, at the last space before the limit where there is one.
fn pieces(tokens: &[i64], most: usize) -> Vec<Vec<i64>> {
    const SPACE: i64 = 16;
    let mut pieces = Vec::new();
    let mut rest = tokens;
    while rest.len() > most {
        let cut = rest[..most].iter().rposition(|&token| token == SPACE).filter(|&at| at > 0).unwrap_or(most);
        pieces.push(rest[..cut].to_vec());
        rest = &rest[cut..];
    }
    pieces.push(rest.to_vec());
    pieces
}

/// `samples` with each pause longer than PAUSE cut to SHORTER of its length.
fn shorter_pauses(samples: &[f32], rate: u32) -> Vec<f32> {
    let long = (rate as f32 * PAUSE) as usize;
    let mut out = Vec::with_capacity(samples.len());
    let mut quiet_from: Option<usize> = None;
    for (i, &sample) in samples.iter().enumerate() {
        if sample.abs() <= QUIET {
            quiet_from.get_or_insert(i);
            continue;
        }
        if let Some(from) = quiet_from.take() {
            let pause = &samples[from..i];
            out.extend_from_slice(if pause.len() < long { pause } else { &pause[..(pause.len() as f32 * SHORTER) as usize] });
        }
        out.push(sample);
    }
    if let Some(from) = quiet_from {
        let pause = &samples[from..];
        out.extend_from_slice(if pause.len() <= long { pause } else { &pause[..(pause.len() as f32 * SHORTER) as usize] });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_token_numbers() {
        let tokens = token_numbers("$ 0\n; 1\n  16\nˈ 156\nab 7\n");
        assert_eq!(tokens.get(&';'), Some(&1));
        assert_eq!(tokens.get(&' '), Some(&16));
        assert_eq!(tokens.get(&'ˈ'), Some(&156));
        assert_eq!(tokens.get(&'$'), Some(&0));
        assert_eq!(tokens.len(), 4, "a line of two characters is no token");
    }

    #[test]
    fn long_clauses_are_cut_at_a_space() {
        let tokens = [1, 2, 16, 3, 4, 16, 5];
        assert_eq!(pieces(&tokens, 4), vec![vec![1, 2], vec![16, 3, 4], vec![16, 5]]);
        assert_eq!(pieces(&[1, 2, 3, 4, 5], 2), vec![vec![1, 2], vec![3, 4], vec![5]]);
        assert_eq!(pieces(&[1, 2], 4), vec![vec![1, 2]]);
    }

    #[test]
    fn long_pauses_are_shortened_and_short_ones_kept() {
        let rate = 100;
        let mut samples = vec![0.5; 10];
        samples.extend(vec![0.0; 50]);
        samples.extend(vec![0.5; 10]);
        samples.extend(vec![0.0; 10]);
        samples.extend(vec![0.5; 10]);
        let out = shorter_pauses(&samples, rate);
        assert_eq!(out.len(), 10 + 10 + 10 + 10 + 10, "the half second becomes a tenth; the tenth stays");
        assert_eq!(shorter_pauses(&[0.0; 50], rate).len(), 10, "a long pause at the end too");
    }

    /// Lines to hear: first clauses of each length, names from many places, numbers, and words a dictionary keeps one way.
    pub(crate) const LINES: &[&str] = &[
        "Hi,",
        "Got it.",
        "I'm Fren.",
        "I run on Ukoo OS.",
        "Otieno,",
        "See you later,",
        "Why should anyone trust you",
        "Rice and beef is a solid combo.",
        "Taxing big corporations is a solid move,",
        "Massage therapy is a great way to help people relax",
        "Skipping the gym is how it starts, so go for ten minutes, then decide.",
        "Did you sleep well?",
        "Wanjiru and Nnamdi are coming at 3:30pm.",
        "Amara, Oluwaseun and Chukwuemeka met Kwame in Accra.",
        "Akosua lives in Kumasi, and Otieno lives in Kisumu.",
        "It costs $5.50, or about ₦8,000.",
        "The meeting is at 10:05 on March 3rd, 2026.",
        "About 2.5 million people live there, roughly 40%.",
        "I live in Nairobi, and I read a lot.",
        "Close the door, it's close to midnight.",
        "Visit zuri.io, then tell Fren what you think.",
        "Honestly, I'd take the earlier train, because the traffic after five is terrible on Fridays.",
    ];

    /// UKOO_LINES=<files of lines, by commas> cargo test --release -- --ignored every_word_is_said --nocapture: each word
    /// of each line through the voice's front end, counted by where its sounds came from, with every word it guessed or
    /// spelled. The guesser is used when it's in the models folder.
    #[test]
    #[ignore]
    fn every_word_is_said() {
        use std::collections::BTreeMap;

        use ukoo_core::phonemes::{self, From, Lexicon};

        use crate::audio::clauses::speakable;
        use crate::audio::guess::Guesser;

        let models = crate::models_folder();
        let lexicon = Lexicon::read(&std::fs::read_to_string(models.join(KOKORO).join(LEXICON)).unwrap());
        let mut guesser = Guesser::load(&models).map_err(|e| println!("no guesser: {e:#}")).ok();
        let mut counts: BTreeMap<From, usize> = BTreeMap::new();
        let mut odd: BTreeMap<(From, String), String> = BTreeMap::new();
        let started = std::time::Instant::now();
        let mut lines = 0;
        for file in std::env::var("UKOO_LINES").expect("UKOO_LINES: files of lines").split(',') {
            for line in std::fs::read_to_string(file).unwrap().lines().filter(|line| !line.trim().is_empty()) {
                lines += 1;
                let mut guess = |word: &str| guesser.as_mut().and_then(|guesser| guesser.sounds(word));
                let (_, said) = phonemes::said(&ukoo_core::spelling::for_voice(&speakable(line)), &lexicon, &mut guess);
                for word in said {
                    *counts.entry(word.from).or_default() += 1;
                    if matches!(word.from, From::Guess | From::Letters | From::Nothing) {
                        odd.insert((word.from, word.word), word.sounds);
                    }
                }
            }
        }
        for ((from, word), sounds) in &odd {
            println!("{from:?}  {word} -> {sounds}");
        }
        println!("{lines} lines in {:.2} s: {counts:?}", started.elapsed().as_secs_f64());
        assert_eq!(counts.get(&From::Nothing), None, "a word left out");
    }

    /// Words apart from one another, as hearing them is compared: small letters, numbers as words, no marks.
    fn plain_words(text: &str) -> Vec<String> {
        ukoo_core::phonemes::spoken(text)
            .to_lowercase()
            .split(|c: char| !(c.is_alphanumeric() || c == '\''))
            .filter(|word| !word.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// Words changed, dropped or added to go from `said` to `heard`.
    fn misheard(said: &[String], heard: &[String]) -> usize {
        let mut row: Vec<usize> = (0..=heard.len()).collect();
        for (i, a) in said.iter().enumerate() {
            let mut next = vec![i + 1];
            for (j, b) in heard.iter().enumerate() {
                next.push((row[j] + usize::from(a != b)).min(row[j + 1] + 1).min(next[j] + 1));
            }
            row = next;
        }
        row[heard.len()]
    }

    #[test]
    fn counts_words_misheard() {
        let words = |text: &str| plain_words(text);
        assert_eq!(misheard(&words("Hi, I'm Fren."), &words("hi i'm fren")), 0);
        assert_eq!(misheard(&words("It costs $5."), &words("it costs five")), 1, "a dropped word");
        assert_eq!(misheard(&words("Say hi to Nnamdi."), &words("say hi to namdi")), 1);
    }

    /// UKOO_NAMES=<a file of names> cargo test --release -- --ignored heard_back --nocapture: LINES, and "Say hi to <name>."
    /// for each name, said in each voice and heard by Parakeet: the share of words it got wrong of the words written, so a
    /// word the voice drops or blurs shows. With espeak-ng (sherpa-onnx 1.13.8's own Kokoro) it was 16.4, 15.2 and 16.4%
    /// for the robot, the woman and the man on LINES alone (30 Nov).
    #[test]
    #[ignore]
    fn heard_back() {
        use clap::ValueEnum;
        use sherpa_onnx::LinearResampler;

        use crate::audio::clauses::speakable;
        use crate::audio::mouth::{THREADS, speed_at};
        use crate::audio::parakeet::Parakeet;
        use crate::audio::voices::Voice;

        let models = crate::models_folder();
        let mut kokoro = Kokoro::load(&models, "model.onnx", THREADS as usize).unwrap();
        println!("the guesser is {}", if kokoro.guesser.is_some() { "in" } else { "missing" });
        let parakeet = Parakeet::load(&models).unwrap();
        let resampler = LinearResampler::create(RATE as i32, 16_000).unwrap();
        let mut lines: Vec<String> = LINES.iter().map(ToString::to_string).collect();
        if let Ok(file) = std::env::var("UKOO_NAMES") {
            lines.extend(std::fs::read_to_string(file).unwrap().split_whitespace().map(|name| format!("Say hi to {name}.")));
        }
        for voice in Voice::value_variants() {
            let (mut words, mut wrong) = (0, 0);
            for line in &lines {
                let samples = kokoro.speak(&speakable(line), voice.speaker(), speed_at(0)).unwrap();
                let sound = resampler.resample(&voice.says(&samples, RATE, line), true);
                resampler.reset();
                let heard = parakeet.hear(&sound).unwrap().text;
                let said = plain_words(line);
                let missed = misheard(&said, &plain_words(&heard));
                (words, wrong) = (words + said.len(), wrong + missed);
                if missed > 0 {
                    println!("{:<6} {line:?} heard {heard:?}", voice.name());
                }
            }
            println!("{}: {words} words, {wrong} misheard ({:.1}%)", voice.name(), 100.0 * wrong as f64 / words as f64);
        }
    }
}
