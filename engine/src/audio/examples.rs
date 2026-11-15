//! Kokoro's voices calling Fren by name, alone or after a greeting, saying "stop", near misses and everyday sentences:
//! the examples `learn/keywords.py` learns the keyword detector from. `ukoo setup` makes them once (INSTALL.md).

use std::path::Path;

use anyhow::{Context, Result, ensure};
use sherpa_onnx::{GenerationConfig, LinearResampler};

use crate::audio::mouth::kokoro;

// The name ends each, or nearly: the detector learns from the second that ends just after the last word.
const CALLS: &[&str] = &[
    "Fren.",
    "Fren?",
    "Fren!",
    "Fren, listen.",
    "Hey Fren.",
    "Hey Fren?",
    "Hey Fren!",
    "Hey, Fren.",
    "Oh, hey Fren.",
    "Hey Fren, listen.",
    "Okay, hey Fren.",
    "Yo, Fren.",
    "Yo Fren!",
    "Hi Fren.",
    "Hello, Fren.",
    "Okay Fren.",
];
const STOP: &[&str] = &["Stop.", "Stop!", "Stop?", "Please stop.", "Okay, stop.", "Stop, stop.", "No, stop."];
// Words that sound close, so the detector learns where the line is.
const NEAR: &[&str] = &[
    "My friend.",
    "A friend of mine.",
    "Hey Fred.",
    "Hey Fran.",
    "Hey there.",
    "Hey, Ben.",
    "French.",
    "Fresh.",
    "Hey, then.",
    "Hey Frank.",
    "Top.",
    "Shop.",
    "Step.",
    "Spot.",
    "Stuff.",
    "Stomp.",
    "Stock.",
    "Stoop.",
    "Hop.",
    "Sock.",
    "Drop.",
    "Store.",
];
const OTHER: &[&str] = &[
    "What's the weather like today?",
    "Can you tell me a joke?",
    "I'm going to make some tea.",
    "Turn the lights on, please.",
    "How was your day?",
    "I need to call my mum later.",
    "What time is it?",
    "Let's go to the kitchen.",
    "That sounds great.",
    "I don't think so.",
    "Remind me to buy milk tomorrow.",
    "Where did I leave my keys?",
    "Play some music for me.",
    "The meeting starts at nine.",
    "I'm so tired today.",
    "What did we talk about yesterday?",
    "Read me the news.",
    "Okay, sounds good.",
    "Yeah, I know.",
    "No, that's not right.",
    "Can you hear me?",
    "Wait a second.",
    "Hold on.",
    "Go to the red tent.",
    "Turn left at the door.",
    "Drive to the charging dock.",
    "How far is the garden?",
    "Thank you.",
    "Good morning.",
    "Good night.",
    "I'll be back in a minute.",
    "Let me think about it.",
    "What do you think?",
    "That was a long day at work.",
    "My sister is coming over tonight.",
    "We should cook rice and beans.",
    "Is it going to rain?",
    "I just got a message from the bank.",
    "Tell me something interesting.",
    "How do I fix this?",
    "Open the window.",
    "I love this song.",
    "Where are we going?",
    "Let's talk about something else.",
    "Can you speak a bit slower?",
    "That's a good idea.",
    "I'm not sure about that.",
    "Maybe later.",
    "What's the capital of Kenya?",
    "Who invented the radio?",
    "The football match is on tonight.",
    "I have a lot of emails to answer.",
    "We're out of bread.",
    "Did you sleep well?",
    "The children are playing outside.",
    "I'm learning to code.",
    "Show me the map.",
    "How much does it cost?",
    "It's really hot in here.",
    "Let's watch a film.",
    "My phone battery is low.",
    "I'm hungry.",
    "Call me later.",
    "Set a timer for ten minutes.",
    "What's on my calendar?",
    "I forgot my password.",
    "The coffee is ready.",
    "Can you help me with my homework?",
    "That's funny.",
    "I can't find it anywhere.",
    "Let's go for a walk.",
    "The train was late again.",
    "We need a new plan.",
    "Who's at the door?",
    "Put it on the table.",
    "I'll do it tomorrow.",
    "This is a great project.",
    "Tell me more about it.",
    "How are you feeling?",
    "Everything is fine.",
    "Be quiet for a moment.",
    "Lower the volume.",
    "What are you doing?",
    "Give me a second.",
    "That's enough for today.",
    "Let's start again.",
    "Go back to the start.",
    "Move a little closer.",
    "Look over there.",
    "I said hello.",
    "Bring me the book.",
];

// Each set: its folder, its phrases, and how many each voice says (every phrase once, or that many picked at random).
const SETS: [(&str, &[&str], usize); 4] =
    [("call", CALLS, CALLS.len()), ("stop", STOP, STOP.len()), ("near", NEAR, 8), ("other", OTHER, 24)];
// Kokoro v1.0's voices, each of which says every set.
const VOICES: usize = 54;
const THREADS: i32 = 8;

/// Whether every set of examples is in `out`, whole.
pub fn made(out: &Path) -> bool {
    SETS.iter().all(|(folder, _, each)| whole(&out.join(folder), *each))
}

fn whole(folder: &Path, each: usize) -> bool {
    let wavs =
        std::fs::read_dir(folder).map_or(0, |files| files.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "wav")).count());
    wavs >= VOICES * each
}

/// Makes the examples in `out` with Kokoro from `models`: every voice says each set at a varied pace, as 16 kHz WAVs.
/// A set already whole is kept, and the paces and picks come out as in one run. Each set is written under another
/// name and renamed once whole, so a stopped run leaves none half made; `made_one` hears its name and minutes of speech.
pub fn make(models: &Path, out: &Path, mut made_one: impl FnMut(&str, f64)) -> Result<()> {
    let kokoro = kokoro(&models.join("tts/kokoro-multi-lang-v1_0"), "model.onnx", THREADS).context("Kokoro didn't load")?;
    ensure!(kokoro.num_speakers() as usize == VOICES, "Kokoro has {} voices, not {VOICES}", kokoro.num_speakers());
    let resampler = LinearResampler::create(kokoro.sample_rate(), 16_000).context("no resampler for Kokoro's rate")?;
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for (folder, phrases, each) in SETS {
        let (done, writing) = (out.join(folder), out.join(format!("{folder}.part")));
        let kept = whole(&done, each);
        if !kept {
            std::fs::remove_dir_all(&done).ok();
            std::fs::remove_dir_all(&writing).ok();
            std::fs::create_dir_all(&writing)?;
        }
        let mut seconds = 0.0;
        for voice in 0..kokoro.num_speakers() {
            for i in 0..each {
                let text = if each == phrases.len() { phrases[i] } else { phrases[next() as usize % phrases.len()] };
                let speed = 0.8 + (next() % 41) as f32 / 100.0;
                if kept {
                    continue;
                }
                let settings = GenerationConfig { sid: voice, speed, ..Default::default() };
                let audio = kokoro.generate_with_config(text, &settings, None::<fn(&[f32], f32) -> bool>).context("Kokoro said nothing")?;
                let samples = resampler.resample(audio.samples(), true);
                resampler.reset();
                seconds += samples.len() as f64 / 16_000.0;
                std::fs::write(writing.join(format!("v{voice:02}-{i:02}.wav")), crate::audio::wav::wav(&samples))?;
            }
        }
        if !kept {
            std::fs::rename(&writing, &done)?;
            made_one(folder, seconds / 60.0);
        }
    }
    Ok(())
}

/// UKOO_MADE=<dir> cargo test --release -- --ignored makes_keyword_examples --nocapture: "Hey Fren", "stop", near
/// misses and everyday sentences in each of Kokoro's voices, at varied pace, as 16 kHz WAVs for learn/keywords.py. A
/// set already there is kept: delete its folder to make it again.
#[test]
#[ignore]
fn makes_keyword_examples() {
    let out = std::env::var("UKOO_MADE").map_or_else(|_| crate::learn_folder().join("made"), std::path::PathBuf::from);
    let started = std::time::Instant::now();
    make(&crate::models_folder(), &out, |folder, minutes| {
        println!("{folder}: {minutes:.1} minutes of speech, {:.0} s in", started.elapsed().as_secs_f64());
    })
    .unwrap();
}
