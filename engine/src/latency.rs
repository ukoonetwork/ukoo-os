//! How long a spoken turn takes, stage by stage, on recorded speech. Gate 0 allows 1.5 s from the end of the words to
//! the first sound of the reply.

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use jiff::Zoned;
    use sherpa_onnx::GenerationConfig;

    use crate::ears::{self, END_OF_SPEECH, read_wav, start_whisper, transcribe};
    use crate::memory::{recall, store::Store, upkeep};
    use crate::mind::{self, Abilities, Body, Mind};
    use crate::mouth::{self, Clauses};
    use crate::ollama::{Client, Message};

    fn median(mut values: Vec<f64>) -> f64 {
        values.sort_by(f64::total_cmp);
        values.get(values.len() / 2).copied().unwrap_or(0.0)
    }

    /// UKOO_CLIPS=<folder of 16 kHz WAVs> UKOO_DB=<a copy of a memory> [UKOO_MIND=<model>] \
    /// cargo test --release -- --ignored voice_round_trip --nocapture (needs Ollama and whisper-server): each stage as
    /// Pebble does it now, Whisper starting at the pause and openers made in advance, against all of it after the silence.
    #[tokio::test]
    #[ignore]
    async fn voice_round_trip() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let clips = PathBuf::from(std::env::var("UKOO_CLIPS").expect("UKOO_CLIPS: a folder of recordings"));
        let store = Store::open(Path::new(&std::env::var("UKOO_DB").expect("UKOO_DB: a copy of a memory"))).unwrap();
        let (ollama, http) = (Client::new("http://localhost:11434").unwrap(), reqwest::Client::new());
        let _whisper = start_whisper(&http, &root.join("models/whisper/ggml-large-v3-turbo.bin")).await.unwrap();
        // UKOO_MIND tries another model; Pebble's is qwen3:14b.
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| mind::MODEL.to_string());
        let mind = Mind::new(&ollama, &model, Body::Nothing, Abilities { hear: true, ..Abilities::default() }).await.unwrap();
        let now = Zoned::now();
        let system = mind.system_prompt(&now, &store.preferences(mind::MOST_PREFERENCES).unwrap(), &upkeep::profile(&store).unwrap());
        mind.warm_up(&ollama, &system, &[]).await.unwrap();

        // Kokoro on a thread of its own, as in Pebble, so it makes the first clause while the Mind writes the rest.
        // UKOO_KOKORO_THREADS tries another number of threads.
        let threads = std::env::var("UKOO_KOKORO_THREADS").ok().and_then(|n| n.parse().ok()).unwrap_or(mouth::THREADS);
        let (to_voice, clauses) = std::sync::mpsc::channel::<String>();
        let (voiced, took) = std::sync::mpsc::channel::<Duration>();
        let tts = root.join("models/tts/kokoro-multi-lang-v1_0");
        std::thread::spawn(move || {
            mouth::urgent();
            let kokoro = mouth::kokoro(&tts, "model.onnx", threads).unwrap();
            let speak = GenerationConfig { sid: 3, speed: 0.9, ..Default::default() };
            kokoro.generate_with_config("Hi.", &speak, None::<fn(&[f32], f32) -> bool>);
            for clause in clauses {
                let started = Instant::now();
                kokoro.generate_with_config(&clause, &speak, None::<fn(&[f32], f32) -> bool>);
                voiced.send(started.elapsed()).ok();
            }
        });

        let mut files: Vec<PathBuf> = std::fs::read_dir(&clips).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "wav")).collect();
        files.sort();
        // The first request after loading is slow while the model pages in.
        transcribe(&http, &read_wav(&files[0]).unwrap(), "").await.unwrap();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        // What Pebble has ready to say at once: the openers it makes while idle, and any short clause made before.
        let mut kept: HashSet<String> = mouth::OPENERS.iter().map(|opener| opener.to_string()).collect();
        let mut rows: Vec<[f64; 10]> = Vec::new();
        let mut dones = Vec::new();
        let mut cut_off = 0;
        println!(
            "{:<5} {:>6} {:>6} {:>6} {:>7} {:>7} {:>7} {:>6} {:>6} {:>6}  first clause",
            "clip", "hear", "then", "recall", "prompt", "word", "clause", "voice", "now", "then"
        );
        for file in &files {
            let samples = read_wav(file).unwrap();
            // As Pebble hears it now: Whisper gets the guess at the pause, and only what it takes past the silence counts.
            let mut pieces = ears::pieces_of(&root.join("models"), &samples);
            // More than one piece: Pebble would have taken its turn before the recording ended, cutting the person off.
            cut_off += usize::from(pieces.len() > 1);
            let Some((whole, guessed)) = pieces.pop() else { continue };
            let heard_at = Instant::now();
            let (said, hear) = match &guessed {
                Some((guess, ahead)) => (transcribe(&http, guess, "").await, heard_at.elapsed().saturating_sub(*ahead)),
                None => (transcribe(&http, &whole, "").await, heard_at.elapsed()),
            };
            let said = match said {
                Ok(said) if !said.is_empty() => said,
                Ok(_) => continue,
                Err(e) => {
                    println!("{}: Whisper failed: {e}", file.display());
                    continue;
                }
            };
            // As on 3 Nov: Whisper on the whole recording, once the silence is over.
            let heard_at = Instant::now();
            transcribe(&http, &samples, "").await.unwrap();
            let hear_then = heard_at.elapsed();
            let recalled_at = Instant::now();
            let memories = recall::recall(&store, &ollama, "embeddinggemma", &said, &now, None).await.unwrap();
            let recall = recalled_at.elapsed();
            let messages = [Message::system(system.clone()), Message::user(mind::message(&said, &memories.lines, None))];
            let (start, mut clauses, mut first): (Instant, Clauses, Option<(Duration, String)>) = (Instant::now(), Clauses::default(), None);
            let reply = mind
                .reply(&ollama, &messages, start, |piece| {
                    if first.is_none()
                        && let Some(clause) = clauses.push(piece).into_iter().next()
                    {
                        to_voice.send(clause.clone()).unwrap();
                        first = Some((start.elapsed(), clause));
                    }
                })
                .await
                .unwrap();
            let (clause_at, clause) = match first {
                Some(first) => first,
                None => {
                    let clause = clauses.finish().unwrap_or_default();
                    to_voice.send(clause.clone()).unwrap();
                    (reply.done, clause)
                }
            };
            let voice_then = took.recv().unwrap();
            dones.push(ms(reply.done));
            let voice = if kept.contains(&clause) { Duration::ZERO } else { voice_then };
            if clause.split_whitespace().count() <= mouth::KEPT_WORDS {
                kept.insert(clause.clone());
            }
            let total = ms(END_OF_SPEECH) + ms(hear) + ms(recall) + ms(clause_at) + ms(voice);
            let then = ms(END_OF_SPEECH) + ms(hear_then) + ms(recall) + ms(clause_at) + ms(voice_then);
            let remembered = memories.lines.iter().map(|line| line.split_whitespace().count()).sum::<usize>() as f64;
            let row = [ms(hear), ms(hear_then), ms(recall), reply.prefill.map_or(0.0, ms), reply.first_word.map_or(0.0, ms), ms(clause_at), ms(voice), total, then, remembered];
            let name = file.file_stem().unwrap().to_string_lossy();
            let guess = if guessed.is_some() { "" } else { " (no guess)" };
            println!(
                "{name:<5} {:>6.0} {:>6.0} {:>6.0} {:>7.0} {:>7.0} {:>7.0} {:>6.0} {:>6.0} {:>6.0}  {clause:?}{guess}",
                row[0], row[1], row[2], row[3], row[4], row[5], row[6], row[7], row[8]
            );
            for line in &memories.lines {
                println!("      remembered: {line}");
            }
            rows.push(row);
        }
        let column = |i: usize| median(rows.iter().map(|r| r[i]).collect());
        let under = rows.iter().filter(|r| r[7] < 1500.0).count();
        println!("Kokoro on {threads} threads; the whole reply written in {:.0} ms (median); {cut_off} recordings cut off", median(dones));
        println!(
            "median ms: end of speech {:.0}, hear {:.0} (whole recording {:.0}), recall {:.0}, prompt read {:.0}, first word {:.0}, first clause {:.0}, voice {:.0}; total {:.0} now, {:.0} as on 3 Nov; {under} of {} under 1.5 s; words remembered {:.0}",
            ms(END_OF_SPEECH), column(0), column(1), column(2), column(3), column(4), column(5), column(6), column(7), column(8), rows.len(), column(9)
        );
    }
}
