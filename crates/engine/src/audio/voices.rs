//! Fren's own voice, picked with `ukoo voice`: the robot voice, or one of Kokoro's natural voices. The voices of the
//! people Fren hears are `speakers`.

use std::ops::Range;
use std::time::Duration;

use anyhow::Result;
use clap::ValueEnum;

use crate::audio::melody::{CALM, Ending, NATURAL};
use crate::audio::mouth::Mouth;
use crate::memory::store::Store;

const SETTING: &str = "voice";
// What a voice says when it's picked.
pub(crate) const SAMPLE: &[&str] = &["Hi,", "this is how I'll sound from now on."];
// Quieter than this share of a clause's loudest sample is silence: about 34 dB down.
const QUIET: f32 = 0.02;
// Kept before the voice starts, so its first sound isn't clipped.
const LEAD_IN: Duration = Duration::from_millis(10);

/// A voice, as `ukoo voice` names it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, ValueEnum)]
pub enum Voice {
    /// A calm machine, neither a man nor a woman (the default)
    #[default]
    Robot,
    /// A woman's natural voice
    Woman,
    /// A man's natural voice
    Man,
}

impl Voice {
    /// The voice picked with `ukoo voice`, or the robot's.
    pub fn chosen(store: &Store) -> Result<Voice> {
        Ok(Voice::kept(store)?.unwrap_or_default())
    }

    /// The voice this memory was given, if it was given one.
    pub fn kept(store: &Store) -> Result<Option<Voice>> {
        Ok(store.setting(SETTING)?.and_then(|name| Voice::named(&name)))
    }

    /// Keeps `self` as the voice Fren speaks in from now on.
    pub fn keep(self, store: &Store) -> Result<()> {
        store.set_setting(SETTING, self.name())
    }

    /// The voice `name` names, as `ukoo voice` and the page do.
    pub fn named(name: &str) -> Option<Voice> {
        Voice::from_str(name.trim(), true).ok()
    }

    /// Every voice's name, in the order `ukoo voice` lists them.
    pub fn names() -> Vec<String> {
        Voice::value_variants().iter().map(|voice| voice.name().to_string()).collect()
    }

    pub fn name(self) -> &'static str {
        match self {
            Voice::Robot => "robot",
            Voice::Woman => "woman",
            Voice::Man => "man",
        }
    }

    /// Kokoro's speaker: af_heart for the robot and the woman, am_puck for the man.
    pub(crate) fn speaker(self) -> usize {
        match self {
            Voice::Robot | Voice::Woman => 3,
            Voice::Man => 18,
        }
    }

    /// Kokoro's sound for `clause` as this voice says it: the robot's sung again lower and steadier, a natural voice's
    /// as Kokoro made it but for a question's end. Each is turned down to the robot's loudness, so a new voice isn't a
    /// louder one.
    pub(crate) fn says(self, samples: &[f32], rate: u32, clause: &str) -> Vec<f32> {
        let ending = Ending::of(clause);
        let (said, level) = match self {
            Voice::Robot => (CALM.apply(samples, rate, ending), 1.0),
            Voice::Woman => (natural(samples, rate, ending), 0.84),
            Voice::Man => (natural(samples, rate, ending), 0.52),
        };
        said.into_iter().map(|sample| sample * level).collect()
    }
}

/// A natural voice's sound as Kokoro made it, with a question's end bent up: Kokoro lets even its questions fall.
fn natural(samples: &[f32], rate: u32, ending: Ending) -> Vec<f32> {
    match ending {
        Ending::Question => NATURAL.bent(samples, rate, ending),
        _ => samples.to_vec(),
    }
}

/// Where the voice starts in a clause's sound: Kokoro begins each one with a little silence.
pub(crate) fn onset(samples: &[f32]) -> usize {
    let loudest = samples.iter().fold(0.0_f32, |loudest, sample| loudest.max(sample.abs()));
    samples.iter().position(|sample| sample.abs() >= loudest * QUIET).unwrap_or(samples.len())
}

/// Where the voice is in a clause's sound: from its first loud sample to just after its last.
pub(crate) fn voiced(samples: &[f32]) -> Range<usize> {
    let loudest = samples.iter().fold(0.0_f32, |loudest, sample| loudest.max(sample.abs()));
    let start = onset(samples);
    let end = samples.iter().rposition(|sample| sample.abs() >= loudest * QUIET).map_or(start, |last| last + 1);
    start..end.max(start)
}

/// Where a clause's sound (at `rate`) starts playing when nothing else is: just before its voice, since the silence
/// Kokoro puts in front of it would only delay the first sound.
pub(crate) fn starts_at(samples: &[f32], rate: u32) -> usize {
    onset(samples).saturating_sub((LEAD_IN.as_secs_f64() * f64::from(rate)) as usize)
}

/// `ukoo voice`: picks the voice for the next `ukoo talk` and lets it say a line, or lists the voices.
pub async fn command(store: &Store, voice: Option<Voice>) -> Result<()> {
    let Some(voice) = voice else {
        let now = Voice::chosen(store)?;
        for each in Voice::value_variants() {
            let about = each.to_possible_value().and_then(|value| value.get_help().map(ToString::to_string)).unwrap_or_default();
            println!("{} {:<5}  {about}", if *each == now { "*" } else { " " }, each.name());
        }
        println!("`ukoo voice <name>` picks one, from the next `ukoo talk`.");
        return Ok(());
    };
    voice.keep(store)?;
    println!("The {} voice, from the next `ukoo talk`.", voice.name());
    match Mouth::new(&crate::models_folder(), voice) {
        Ok(mouth) => {
            for clause in SAMPLE {
                mouth.say(clause);
            }
            while mouth.busy() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            // The speaker's own buffer still holds the end of the line.
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        Err(e) => println!("It couldn't say a line: {e:#}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Instant;

    use sherpa_onnx::LinearResampler;

    use super::*;
    use crate::audio::clauses::{Clauses, at_dashes};
    use crate::audio::kokoro::{Kokoro, RATE};
    use crate::audio::mouth::{STEPS, THREADS, speed_at};
    use crate::audio::sounds::dash;

    fn kokoro() -> Kokoro {
        Kokoro::load(&crate::models_folder(), "model.onnx", THREADS as usize).expect("Kokoro")
    }

    #[test]
    fn each_name_the_page_is_given_picks_its_voice() {
        for name in Voice::names() {
            assert_eq!(Voice::named(&name).map(Voice::name), Some(name.as_str()));
        }
        assert_eq!(Voice::named(" Woman "), Some(Voice::Woman), "as typed");
        assert_eq!(Voice::named("af_heart"), None, "never a model's own name");
    }

    #[test]
    fn the_robot_is_the_default() {
        assert_eq!(Voice::default(), Voice::Robot);
        assert_eq!(Voice::chosen(&Store::in_memory().unwrap()).unwrap(), Voice::Robot);
    }

    #[test]
    fn keeps_the_voice_picked_but_not_one_it_doesnt_know() {
        let store = Store::in_memory().unwrap();
        store.set_setting(SETTING, "man").unwrap();
        assert_eq!(Voice::chosen(&store).unwrap(), Voice::Man);
        store.set_setting(SETTING, "squeaky").unwrap();
        assert_eq!(Voice::chosen(&store).unwrap(), Voice::Robot);
    }

    #[test]
    fn its_names_are_what_ukoo_voice_takes() {
        for voice in Voice::value_variants() {
            assert_eq!(Voice::from_str(voice.name(), true), Ok(*voice));
        }
        assert_eq!(Voice::from_str("Woman", true), Ok(Voice::Woman));
    }

    #[test]
    fn every_voice_speaks_english() {
        // Kokoro's first 28 speakers are its American and British ones.
        assert!(Voice::value_variants().iter().all(|voice| (0..28).contains(&voice.speaker())));
    }

    #[test]
    fn a_natural_voice_is_kokoros_turned_down() {
        let sound: Vec<f32> = (0..2400).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        for voice in [Voice::Woman, Voice::Man] {
            let said = voice.says(&sound, 24_000, "Hi.");
            let level = said[100] / sound[100];
            assert!(level > 0.0 && level <= 1.0, "{voice:?} at {level}");
            assert!(said.iter().zip(&sound).all(|(s, o)| (s - o * level).abs() < 1e-6), "{voice:?}");
        }
    }

    #[test]
    fn a_natural_voice_bends_only_a_question() {
        let hum: Vec<f32> = (0..24_000).map(|i| (std::f32::consts::TAU * 200.0 * i as f32 / 24_000.0).sin() * 0.5).collect();
        for voice in [Voice::Woman, Voice::Man] {
            assert_ne!(voice.says(&hum, 24_000, "You good?"), voice.says(&hum, 24_000, "You good."), "{voice:?}");
        }
    }

    #[test]
    fn a_clause_plays_from_just_before_its_voice() {
        let rate = 24_000;
        let mut sound = vec![0.0; 2_400];
        sound.extend(vec![0.001; 240]);
        sound.extend((0..4_800).map(|i| (i as f32 * 0.05).sin() * 0.5));
        assert_eq!(onset(&sound), 2_641, "a breath far below the voice is silence");
        assert_eq!(starts_at(&sound, rate), 2_641 - 240, "10 ms stay before the voice");
        assert_eq!(starts_at(&sound[2_641..], rate), 0, "a clause that starts loud plays as made");
        assert_eq!(starts_at(&[0.0; 100], rate), 0, "nothing in it is louder than the rest");
        assert_eq!(starts_at(&[], rate), 0);
    }

    #[test]
    fn the_voice_is_between_its_first_and_last_loud_sample() {
        let mut sound = vec![0.0; 100];
        sound.extend(vec![0.5; 300]);
        sound.extend(vec![0.001; 50]);
        assert_eq!(voiced(&sound), 100..400, "the silence before and the breath after aren't voice");
        assert_eq!(voiced(&[]), 0..0);
    }

    #[test]
    fn the_robot_is_sung_again() {
        let hum: Vec<f32> = (0..12_000).map(|i| (std::f32::consts::TAU * 200.0 * i as f32 / 24_000.0).sin() * 0.5).collect();
        let sung = Voice::Robot.says(&hum, 24_000, "Hi.");
        assert_eq!(sung.len(), hum.len());
        assert_ne!(sung, hum);
    }

    /// The pitch every 10 ms by YIN, a reader apart from the melody's own, where the sound is voiced and no quieter than
    /// a quarter of its loudest: nobody hears a tune in the breath and hum at a clause's end.
    fn heard_pitch(x: &[f32], rate: u32) -> Vec<Option<f32>> {
        let rate = rate as f32;
        let (hop, window) = ((rate / 100.0) as usize, (rate * 0.03) as usize);
        let (shortest, longest) = ((rate / 500.0) as usize, (rate / 60.0) as usize);
        let frames: Vec<&[f32]> =
            (0..x.len().saturating_sub(window + longest + 1) / hop).map(|f| &x[f * hop..f * hop + window + longest + 1]).collect();
        let loudness: Vec<f32> = frames.iter().map(|a| (a[..window].iter().map(|s| s * s).sum::<f32>() / window as f32).sqrt()).collect();
        let loudest = loudness.iter().fold(0.0f32, |m, &l| m.max(l));
        frames
            .iter()
            .zip(&loudness)
            .map(|(a, &loud)| {
                if loud < 0.25 * loudest {
                    return None;
                }
                let d: Vec<f32> = (0..=longest).map(|lag| (0..window).map(|i| (a[i] - a[i + lag]).powi(2)).sum()).collect();
                let mut total = 0.0;
                let cmnd: Vec<f32> = d
                    .iter()
                    .enumerate()
                    .map(|(lag, &v)| {
                        if lag == 0 {
                            return 1.0;
                        }
                        total += v;
                        v * lag as f32 / total.max(1e-12)
                    })
                    .collect();
                let lag = (shortest..longest).find(|&l| cmnd[l] < 0.15 && cmnd[l] <= cmnd[l + 1])?;
                let (p, c, n) = (cmnd[lag - 1], cmnd[lag], cmnd[lag + 1]);
                let curve = p - 2.0 * c + n;
                Some(rate / (lag as f32 + if curve > 1e-9 { 0.5 * (p - n) / curve } else { 0.0 }))
            })
            .collect()
    }

    /// Semitones from a clause's middle, its median pitch, to where its heard voice ends, the median of its last 60 ms.
    fn rise(x: &[f32], rate: u32) -> f32 {
        let median = |mut v: Vec<f32>| {
            v.sort_by(f32::total_cmp);
            v[v.len() / 2]
        };
        let pitch: Vec<(usize, f32)> =
            heard_pitch(x, rate).iter().enumerate().filter_map(|(i, hz)| hz.map(|hz| (i, 12.0 * hz.log2()))).collect();
        let middle = median(pitch.iter().map(|p| p.1).collect());
        // A reading an octave or more off is YIN's own slip.
        let pitch: Vec<(usize, f32)> = pitch.into_iter().filter(|p| (p.1 - middle).abs() <= 10.0).collect();
        let last = pitch.last().map_or(0, |p| p.0);
        median(pitch.iter().filter(|p| p.0 + 6 > last).map(|p| p.1).collect()) - middle
    }

    /// cargo test --release -- --ignored questions_rise_in_every_voice --nocapture: Kokoro ends a question the way it
    /// ends anything, falling, so each voice must end its questions higher than Kokoro did.
    #[test]
    #[ignore]
    fn questions_rise_in_every_voice() {
        const QUESTIONS: [&str; 10] = [
            "Did you sleep well?",
            "Are you okay?",
            "Want to see it?",
            "Do you want me to look it up?",
            "Can you hear me?",
            "Really?",
            "Is that the one you meant?",
            "What did you eat today?",
            "How was your day?",
            "That was fun, right?",
        ];
        let mut kokoro = kokoro();
        let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
        for voice in Voice::value_variants() {
            let (mut own, mut heard) = (Vec::new(), Vec::new());
            for question in QUESTIONS {
                let sound = kokoro.speak(question, voice.speaker(), speed_at(0)).unwrap();
                own.push(rise(&sound, RATE));
                heard.push(rise(&voice.says(&sound, RATE, question), RATE));
            }
            let each = |v: &[f32]| v.iter().map(|r| format!("{r:+.1}")).collect::<Vec<_>>().join(" ");
            println!("{:<5} Kokoro {:+.1} ({})", voice.name(), mean(&own), each(&own));
            println!("{:<5} heard  {:+.1} ({})", "", mean(&heard), each(&heard));
            assert!(mean(&heard) >= 2.0, "{}'s questions end {:+.1} semitones from their middle", voice.name(), mean(&heard));
            assert!(heard.iter().filter(|&&r| r >= 1.0).count() >= 9, "{} let questions fall: {}", voice.name(), each(&heard));
        }
    }

    /// UKOO_MADE=<dir> cargo test --release -- --ignored says_a_sample --nocapture: a few lines in each voice, clause by
    /// clause as Fren speaks them, as sample-<voice>.wav (16 kHz), to hear a change to a voice without starting Fren
    #[test]
    #[ignore]
    fn says_a_sample() {
        let out = std::env::var("UKOO_MADE").map_or_else(|_| std::env::temp_dir(), PathBuf::from);
        let mut kokoro = kokoro();
        let resampler = LinearResampler::create(RATE as i32, 16_000).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        for voice in Voice::value_variants() {
            let mut said = Vec::new();
            for clause in [
                "Hi,",
                "I'm Fren.",
                "I run on Ukoo OS.",
                "Read about me at ukoo.network.",
                "Skipping the gym is how it starts,",
                "so go for ten minutes, then decide.",
                "Did you sleep well?",
            ] {
                let audio = kokoro.speak(clause, voice.speaker(), speed_at(0)).unwrap();
                said.extend(resampler.resample(&voice.says(&audio, RATE, clause), true));
                resampler.reset();
            }
            let file = out.join(format!("sample-{}.wav", voice.name()));
            std::fs::write(&file, crate::audio::ears::wav(&said)).unwrap();
            println!("{:.1} s of speech in {}", said.len() as f64 / 16_000.0, file.display());
        }
    }

    /// cargo test --release -- --ignored kokoro_by_length --nocapture: what Kokoro takes for first clauses of each
    /// length, at Fren's pace and thread count, and how long each one's sound stays silent before the voice starts.
    #[test]
    #[ignore]
    fn kokoro_by_length() {
        let mut kokoro = kokoro();
        let (speaker, speed) = (Voice::Robot.speaker(), speed_at(0));
        kokoro.speak("Hi.", speaker, speed).unwrap();
        let rate = RATE;
        for clause in [
            "Yo,",
            "Okay,",
            "Otieno,",
            "See you later,",
            "Why should anyone trust you",
            "Rice and beef is a solid combo.",
            "Taxing big corporations is a solid move,",
            "Massage therapy is a great way to help people relax",
        ] {
            // The fastest of three, so a busy moment on the Mac doesn't count against one of them.
            let (mut best, mut sound) = (f64::MAX, Vec::new());
            for _ in 0..3 {
                let start = Instant::now();
                let audio = kokoro.speak(clause, speaker, speed).unwrap();
                sound = Voice::Robot.says(&audio, rate, clause);
                best = best.min(start.elapsed().as_secs_f64());
            }
            let seconds = |samples: usize| samples as f64 / f64::from(rate);
            println!(
                "{:>4.0} ms for {:.2} s of sound, silent for its first {:.0} ms, {:.0} ms once trimmed  {clause:?}",
                best * 1000.0,
                seconds(sound.len()),
                seconds(onset(&sound)) * 1000.0,
                seconds(onset(&sound) - starts_at(&sound, rate)) * 1000.0
            );
        }
    }

    /// UKOO_MADE=<dir> cargo test --release -- --ignored says_replies --nocapture: replies whose first sentence runs
    /// long, cut and voiced clause by clause as Fren says them, as replies-<voice>.wav (16 kHz) with a second between
    /// replies, to hear where the first clause ends and the bip at a dash
    #[test]
    #[ignore]
    fn says_replies() {
        const REPLIES: &[&str] = &[
            "Bro, you're getting into physics and ML? I'd say start with 'The Feynman Lectures on Physics'\u{2014}it's dense but worth \
             it. And for ML, 'Hands-On Machine Learning with Scikit-Learn, Keras, and TensorFlow' is a beast.",
            "Taxing big corporations is a solid move, but only if the money reaches schools and roads.",
            "Rice and beef is a solid combo. Add some greens and you've got a proper meal.",
            "Massage therapy is a great way to help people relax, and good therapists stay booked.",
            "The mind of the machine is just the start. What matters is what it does with it.",
            "Sleep is the best way to fix most problems, or at least to stop making them worse.",
            "One API is the way to go, because nobody wants to plug into ten different banks.",
            "Hectic days are the ones that make the best stories, as long as you rest after.",
            "Skipping is how it starts. Go for ten minutes, then decide.",
        ];
        let out = std::env::var("UKOO_MADE").map_or_else(|_| std::env::temp_dir(), PathBuf::from);
        let mut kokoro = kokoro();
        let resampler = LinearResampler::create(RATE as i32, 16_000).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        for voice in Voice::value_variants() {
            let mut said = Vec::new();
            for reply in REPLIES {
                let mut clauses = Clauses::default();
                let mut cut = clauses.push(reply);
                cut.extend(clauses.finish());
                if *voice == Voice::Robot {
                    println!("{}", cut.join(" | "));
                }
                for (n, clause) in cut.iter().enumerate() {
                    for (m, words) in at_dashes(clause).into_iter().enumerate() {
                        if m > 0 {
                            said.extend(dash(16_000));
                        }
                        let audio = kokoro.speak(words, voice.speaker(), speed_at(0)).unwrap();
                        let sound = voice.says(&audio, RATE, words);
                        // A reply's first clause plays into a quiet speaker; the rest follow on.
                        let from = if n + m == 0 { starts_at(&sound, RATE) } else { 0 };
                        said.extend(resampler.resample(&sound[from..], true));
                        resampler.reset();
                    }
                }
                said.extend(vec![0.0; 16_000]);
            }
            let file = out.join(format!("replies-{}.wav", voice.name()));
            std::fs::write(&file, crate::audio::ears::wav(&said)).unwrap();
            println!("{:.1} s of speech in {}", said.len() as f64 / 16_000.0, file.display());
        }
    }

    /// cargo test --release -- --ignored kokoro_speed --nocapture
    #[test]
    #[ignore]
    fn kokoro_speed() {
        // Core ML was tried: 1.9 s for a 1.1 s clause, against 0.3 s on the CPU.
        // The int8 model was tried: about twice as slow on the CPU, 0.67 s against 0.31 s for a 1.1 s clause.
        for threads in [4, 8] {
            let mut kokoro = Kokoro::load(&crate::models_folder(), "model.onnx", threads).expect("Kokoro");
            let mut took = Vec::new();
            for clause in ["Hi.", "Hi, I'm Fren!", "I can drive to known places and turn on the spot.", "Hi, I'm Fren!"] {
                let start = Instant::now();
                let audio = kokoro.speak(clause, Voice::Robot.speaker(), 1.0).unwrap();
                let made = start.elapsed();
                Voice::Robot.says(&audio, RATE, clause);
                let sung = start.elapsed() - made;
                took.push(format!(
                    "{:.2}s + {:.1} ms melody for {:.1}s",
                    made.as_secs_f64(),
                    sung.as_secs_f64() * 1000.0,
                    audio.len() as f64 / f64::from(RATE)
                ));
            }
            println!("{threads} threads: {}", took.join(" | "));
        }
    }

    /// cargo test --release -- --ignored each_pace_step_is_heard --nocapture
    #[test]
    #[ignore]
    fn each_pace_step_is_heard() {
        let mut kokoro = kokoro();
        let lines = [
            "I can drive to known places and turn on the spot.",
            "Sure, that sounds like a plan, let me know how it goes tomorrow.",
            "Honestly, I'd take the earlier train, because the traffic after five is terrible on Fridays.",
        ];
        // The robot's melody keeps Kokoro's length, and the woman is the robot's speaker.
        for voice in [Voice::Robot, Voice::Man] {
            let mut voiced = |pace: i8| -> f64 {
                lines
                    .iter()
                    .map(|line| {
                        let samples = kokoro.speak(line, voice.speaker(), speed_at(pace)).unwrap();
                        let loudest = samples.iter().fold(0.0_f32, |loudest, sample| loudest.max(sample.abs()));
                        let end = samples.iter().rposition(|sample| sample.abs() >= loudest * QUIET).unwrap_or(0);
                        end.saturating_sub(onset(&samples)) as f64 / f64::from(RATE)
                    })
                    .sum()
            };
            let lengths: Vec<f64> = (-STEPS..=STEPS).map(&mut voiced).collect();
            println!("{}: {}", voice.name(), lengths.iter().map(|s| format!("{s:.2} s")).collect::<Vec<_>>().join(", "));
            for (pace, pair) in (-STEPS..).zip(lengths.windows(2)) {
                // A step faster went unheard at 4 to 7% shorter.
                let shorter = 1.0 - pair[1] / pair[0];
                assert!(shorter >= 0.08, "{}: {pace} to {} is only {:.0}% shorter", voice.name(), pace + 1, shorter * 100.0);
            }
        }
    }

    /// cargo test --release -- --ignored spells_so_its_heard --nocapture: the robot voice spells words, and Fren's own
    /// hearing writes down the letters: run together as Kokoro said them before, and one at a time with a pair as
    /// "double", as Fren says them now. A word counts when every letter is heard as a letter.
    #[test]
    #[ignore]
    fn spells_so_its_heard() {
        const WORDS: [&str; 10] = ["jumbo", "Zuri", "Amara", "Ukoo", "Nairobi", "bookkeeper", "Imani", "giraffe", "RunPod", "Wanjiru"];
        let models = crate::models_folder();
        let mut kokoro = kokoro();
        let parakeet = crate::audio::parakeet::Parakeet::load(&models).unwrap();
        let resampler = LinearResampler::create(RATE as i32, 16_000).unwrap();
        let (speaker, speed) = (Voice::Robot.speaker(), speed_at(0));
        let mut caught = [0, 0];
        for word in WORDS {
            let clause = format!("{}.", ukoo_core::spelling::spelled(word));
            for (way, said) in [clause.clone(), ukoo_core::spelling::for_voice(&clause)].iter().enumerate() {
                let sounds = kokoro.sounds(said);
                let audio = kokoro.say(&sounds, speaker, speed).unwrap();
                let sound = resampler.resample(&Voice::Robot.says(&audio, RATE, said), true);
                resampler.reset();
                let heard = parakeet.hear(&sound).unwrap().text;
                let right = letters_of(&heard).eq_ignore_ascii_case(&word.chars().filter(|c| c.is_alphabetic()).collect::<String>());
                caught[way] += usize::from(right);
                println!("{word:<11} {:<9} heard {heard:?}{}", ["together", "apart"][way], if right { "" } else { "  missed" });
            }
        }
        println!("every letter caught: {} of {} run together, {} of {} one at a time", caught[0], WORDS.len(), caught[1], WORDS.len());
        assert!(caught[1] > caught[0], "said one at a time, no more words were caught");
    }

    /// The letters heard as letters, "double" before one read as two; a word heard whole adds none.
    fn letters_of(heard: &str) -> String {
        let (mut letters, mut double) = (String::new(), false);
        for word in heard.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()) {
            if word.eq_ignore_ascii_case("double") {
                double = true;
                continue;
            }
            if word.chars().count() == 1 {
                letters.push_str(&word.repeat(if double { 2 } else { 1 }));
            }
            double = false;
        }
        letters
    }
}
