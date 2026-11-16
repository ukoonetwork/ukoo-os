//! How long a spoken turn takes, stage by stage, on recorded speech. Gate 0 allows 1.5 s from the end of the words to
//! the first sound of the reply.

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};

    use jiff::Zoned;
    use sherpa_onnx::GenerationConfig;
    use ukoo_core::Message;
    use ukoo_core::contract::{self, Abilities, Body};

    use crate::audio::clauses::{Clauses, for_kokoro};
    use crate::audio::ears::{self, END_OF_SPEECH, read_wav};
    use crate::audio::mouth;
    use crate::audio::parakeet::Parakeet;
    use crate::audio::voices::{Voice, onset, starts_at};
    use crate::memory::{recall, store::Store, upkeep};
    use crate::mind::Mind;
    use crate::mind::ollama::Client;

    fn median(mut values: Vec<f64>) -> f64 {
        values.sort_by(f64::total_cmp);
        values.get(values.len() / 2).copied().unwrap_or(0.0)
    }

    /// cargo test --release -- --ignored reads_ahead_when_the_history_moves --nocapture (needs Ollama): a made-up
    /// conversation at the turn where its history's start moves by a block, as every fourth turn's does, replied to
    /// straight after the turn before, and again with the shortened prompt read ahead: what Ollama read for the reply.
    #[tokio::test]
    #[ignore]
    async fn reads_ahead_when_the_history_moves() {
        let ollama = Client::for_evals();
        let mind = Mind::new(&ollama, contract::MODEL, Body::Nothing, Abilities { hear: true, ..Abilities::default() }).await.unwrap();
        let system = mind.contract.system_prompt(&Zoned::now(), &[], &[]);
        let line = |i: usize| {
            format!(
                "Turn {i}: the goats got into the garden again, ate half the beans, and the fence I fixed on Sunday is down by the gate."
            )
        };
        let talk: Vec<Message> = (0..26)
            .map(|i| match i % 2 {
                0 => Message::user(contract::message(&line(i), &[], None)),
                _ => Message::assistant(
                    serde_json::json!({ "say": format!("Reply {i}: goats always win; put the wire lower."), "do": [] }).to_string(),
                ),
            })
            .collect();
        let asked = |before: &[Message], i: usize| {
            let mut messages = vec![Message::system(system.clone())];
            messages.extend_from_slice(&before[contract::history_start(before)..]);
            messages.push(Message::user(contract::message(&line(i), &[], None)));
            messages
        };
        assert_ne!(contract::history_start(&talk[..24]), contract::history_start(&talk));
        for ahead in [false, true] {
            mind.reply(&ollama, &asked(&talk[..24], 24), Instant::now(), |_| {}).await.unwrap();
            if ahead {
                let (model, messages, opts) = mind.read_ahead(system.clone(), &talk[contract::history_start(&talk)..]);
                ollama.chat(&model, &messages, &opts, |_| {}).await.unwrap();
            }
            let reply = mind.reply(&ollama, &asked(&talk, 26), Instant::now(), |_| {}).await.unwrap();
            println!(
                "{}: read {} tokens in {:.2} s for the reply",
                if ahead { "read ahead" } else { "as before" },
                reply.prompt_tokens.unwrap_or(0),
                reply.prefill.unwrap_or_default().as_secs_f64()
            );
        }
    }

    /// [UKOO_SPEECH=<a folder of kept speech>] cargo test --release -- --ignored pauses_mid_turn --nocapture: how a shorter
    /// silence would cut people off. Each kept turn is split at its first pause at least that long, and what came
    /// before is heard and judged as Fren judges the end of a turn.
    #[test]
    #[ignore]
    fn pauses_mid_turn() {
        let models = crate::models_folder();
        let kept = std::env::var("UKOO_SPEECH").map(PathBuf::from).unwrap_or_else(|_| crate::memory_folder().join("speech"));
        let parakeet = Parakeet::load(&models).unwrap();
        let mut files = Vec::new();
        for folder in std::fs::read_dir(&kept).unwrap().flatten() {
            files.extend(
                std::fs::read_dir(folder.path())
                    .unwrap()
                    .flatten()
                    .map(|file| file.path())
                    .filter(|path| path.extension().is_some_and(|e| e == "wav")),
            );
        }
        files.sort();
        const SILENCES: [usize; 5] = [250, 300, 350, 400, 500];
        // At each silence: turns cut, and of those, what came before looked finished, unfinished, or neither.
        let mut cuts = [[0usize; 4]; SILENCES.len()];
        let mut heard: HashMap<(usize, usize), String> = HashMap::new();
        let mut shown = 0;
        for (n, file) in files.iter().enumerate() {
            let samples = read_wav(file).unwrap();
            let speech = ears::speech_in(&models, &samples, Duration::from_millis(SILENCES[0] as u64));
            for (k, silence) in SILENCES.iter().enumerate() {
                let Some(cut) = speech.windows(2).find(|pair| pair[1].0.saturating_sub(pair[0].1) >= silence * 16).map(|pair| pair[0].1)
                else {
                    continue;
                };
                let before = heard
                    .entry((n, cut))
                    .or_insert_with(|| parakeet.hear(&samples[..cut]).map(|heard| heard.text).unwrap_or_default())
                    .clone();
                let judged = ears::finished(&before);
                cuts[k][0] += 1;
                cuts[k][match judged {
                    Some(true) => 1,
                    Some(false) => 2,
                    None => 3,
                }] += 1;
                if *silence == 300 && judged == Some(true) && shown < 30 {
                    shown += 1;
                    let after = parakeet.hear(&samples[cut..]).map(|heard| heard.text).unwrap_or_default();
                    println!("cut at 0.3 s: \"{before}\" | \"{after}\"");
                }
            }
        }
        println!("{} kept turns", files.len());
        for (k, silence) in SILENCES.iter().enumerate() {
            let [cut, done, unfinished, unclear] = cuts[k];
            println!(
                "silence {silence} ms: {cut} turns cut; before the cut it looked finished in {done}, unfinished in {unfinished}, unclear in {unclear}"
            );
        }
    }

    /// UKOO_CLIPS=<folder of 16 kHz WAVs> UKOO_DB=<a copy of a memory> [UKOO_MIND=<model>] \
    /// cargo test --release -- --ignored voice_round_trip --nocapture (needs Ollama): each stage as Fren does it now,
    /// Parakeet starting at the pause and openers made in advance, against Parakeet on all of it after the silence and
    /// the first clause made then. "Heard" also counts the silence Kokoro's sound starts with, before the voice.
    #[tokio::test]
    #[ignore]
    async fn voice_round_trip() {
        let models = crate::models_folder();
        let clips = PathBuf::from(std::env::var("UKOO_CLIPS").expect("UKOO_CLIPS: a folder of recordings"));
        let store = Store::open(Path::new(&std::env::var("UKOO_DB").expect("UKOO_DB: a copy of a memory"))).unwrap();
        let ollama = Client::for_evals();
        let parakeet = Parakeet::load(&models).unwrap();
        // UKOO_MIND tries another model; Fren's is qwen3:14b.
        let model = std::env::var("UKOO_MIND").unwrap_or_else(|_| contract::MODEL.to_string());
        let mind = Mind::new(&ollama, &model, Body::Nothing, Abilities { hear: true, ..Abilities::default() }).await.unwrap();
        let now = Zoned::now();
        let system =
            mind.contract.system_prompt(&now, &store.preferences(contract::MOST_PREFERENCES).unwrap(), &upkeep::profile(&store).unwrap());
        mind.warm_up(&ollama, &system, &[]).await.unwrap();

        // Kokoro on a thread of its own, as in Fren, so it makes the first clause while the Mind writes the rest.
        // UKOO_KOKORO_THREADS tries another number of threads.
        let threads = std::env::var("UKOO_KOKORO_THREADS").ok().and_then(|n| n.parse().ok()).unwrap_or(mouth::THREADS);
        let (to_voice, clauses) = std::sync::mpsc::channel::<String>();
        // How long each clause took to make, and how long its sound is silent before the voice starts.
        let (voiced, took) = std::sync::mpsc::channel::<(Duration, Duration)>();
        let tts = models.join("tts/kokoro-multi-lang-v1_0");
        std::thread::spawn(move || {
            mouth::urgent();
            let kokoro = mouth::kokoro(&tts, "model.onnx", threads).unwrap();
            let voice = Voice::default();
            let speak = GenerationConfig { sid: voice.speaker(), speed: mouth::speed_at(0), ..Default::default() };
            kokoro.generate_with_config("Hi.", &speak, None::<fn(&[f32], f32) -> bool>);
            let rate = kokoro.sample_rate();
            for clause in clauses {
                let started = Instant::now();
                let made = kokoro.generate_with_config(&for_kokoro(&clause), &speak, None::<fn(&[f32], f32) -> bool>);
                let sound = made.map(|audio| voice.says(audio.samples(), rate as u32, &clause)).unwrap_or_default();
                // A reply's first clause plays into a quiet speaker, from just before its voice, as Fren's does.
                let sound = &sound[starts_at(&sound, rate as u32)..];
                let took = started.elapsed();
                voiced.send((took, Duration::from_secs_f64(onset(sound) as f64 / f64::from(rate)))).ok();
            }
        });

        let mut files: Vec<PathBuf> =
            std::fs::read_dir(&clips).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "wav")).collect();
        files.sort();
        // The first request after loading is slow while the model pages in.
        parakeet.hear(&read_wav(&files[0]).unwrap()).unwrap();
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        // What Fren has ready to say at once: the openers it makes while idle, and any short clause made before.
        let mut kept: HashSet<String> = mouth::OPENERS.iter().map(|opener| opener.to_string()).collect();
        let mut rows: Vec<[f64; 14]> = Vec::new();
        let mut dones = Vec::new();
        let mut voiced_beside: Vec<(String, f64)> = Vec::new();
        let mut cut_off = 0;
        println!(
            "{:<5} {:>6} {:>6} {:>6} {:>7} {:>7} {:>7} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6}  first clause",
            "clip", "hear", "then", "recall", "prompt", "word", "clause", "voice", "now", "then", "early", "tokens", "silent", "heard"
        );
        for file in &files {
            let samples = read_wav(file).unwrap();
            // As Fren hears it now: Parakeet gets the guess at the pause, and only what it takes past the silence counts.
            let mut pieces = ears::pieces_of(&models, &samples);
            // More than one piece: Fren would have taken its turn before the recording ended, cutting the person off.
            cut_off += usize::from(pieces.len() > 1);
            let Some((whole, guessed)) = pieces.pop() else { continue };
            let heard_at = Instant::now();
            // `early`: how long before the silence ends the guess's words are ready, were the Mind to start on them.
            let (said, hear, early) = match &guessed {
                Some((guess, ahead)) => {
                    let said = parakeet.hear(guess).map(|heard| heard.text);
                    (said, heard_at.elapsed().saturating_sub(*ahead), ahead.saturating_sub(heard_at.elapsed()))
                }
                None => (parakeet.hear(&whole).map(|heard| heard.text), heard_at.elapsed(), Duration::ZERO),
            };
            let said = match said {
                Ok(said) if !said.is_empty() => said,
                Ok(_) => continue,
                Err(e) => {
                    println!("{}: Parakeet failed: {e}", file.display());
                    continue;
                }
            };
            // Without the guess: Parakeet on the whole recording, once the silence is over.
            let heard_at = Instant::now();
            parakeet.hear(&samples).unwrap();
            let hear_then = heard_at.elapsed();
            let recalled_at = Instant::now();
            let memories = recall::recall(&store, &ollama, "embeddinggemma", &recall::Request::new(&said), &now).await.unwrap();
            let recall = recalled_at.elapsed();
            let messages = [Message::system(system.clone()), Message::user(contract::message(&said, &memories.lines, None))];
            let (start, mut clauses, mut first): (Instant, Clauses, Option<(Duration, String)>) =
                (Instant::now(), Clauses::default(), None);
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
            let (voice_then, silent) = took.recv().unwrap();
            dones.push(ms(reply.done));
            voiced_beside.push((clause.clone(), ms(voice_then)));
            let voice = if kept.contains(&clause) { Duration::ZERO } else { voice_then };
            if clause.split_whitespace().count() <= mouth::KEPT_WORDS {
                kept.insert(clause.clone());
            }
            let total = ms(END_OF_SPEECH) + ms(hear) + ms(recall) + ms(clause_at) + ms(voice);
            let then = ms(END_OF_SPEECH) + ms(hear_then) + ms(recall) + ms(clause_at) + ms(voice_then);
            let remembered = memories.lines.iter().map(|line| line.split_whitespace().count()).sum::<usize>() as f64;
            let row = [
                ms(hear),
                ms(hear_then),
                ms(recall),
                reply.prefill.map_or(0.0, ms),
                reply.first_word.map_or(0.0, ms),
                ms(clause_at),
                ms(voice),
                total,
                then,
                remembered,
                ms(early),
                reply.prompt_tokens.unwrap_or(0) as f64,
                ms(silent),
                total + ms(silent),
            ];
            let name = file.file_stem().unwrap().to_string_lossy();
            let guess = if guessed.is_some() { "" } else { " (no guess)" };
            println!(
                "{name:<5} {:>6.0} {:>6.0} {:>6.0} {:>7.0} {:>7.0} {:>7.0} {:>6.0} {:>6.0} {:>6.0} {:>6.0} {:>6.0} {:>6.0} {:>6.0}  {clause:?}{guess}",
                row[0], row[1], row[2], row[3], row[4], row[5], row[6], row[7], row[8], row[10], row[11], row[12], row[13]
            );
            for line in &memories.lines {
                println!("      remembered: {line}");
            }
            rows.push(row);
        }
        // The same first clauses again with the Mind idle: what voicing them beside its writing costs.
        let alone: Vec<f64> = voiced_beside
            .iter()
            .map(|(clause, _)| {
                to_voice.send(clause.clone()).unwrap();
                ms(took.recv().unwrap().0)
            })
            .collect();
        println!(
            "Kokoro on each first clause: {:.0} ms beside the Mind's writing, {:.0} ms with the Mind idle (medians)",
            median(voiced_beside.iter().map(|(_, took)| *took).collect()),
            median(alone)
        );
        let column = |i: usize| median(rows.iter().map(|r| r[i]).collect());
        let under = rows.iter().filter(|r| r[7] < 1500.0).count();
        println!(
            "heard: the voice starts {:.0} ms into the first clause's sound (median), so the first sound is heard {:.0} ms after the words end; {} of {} under 1.5 s",
            column(12),
            column(13),
            rows.iter().filter(|r| r[13] < 1500.0).count(),
            rows.len()
        );
        let at_the_guess: Vec<f64> = rows.iter().map(|r| r[7] - r[10]).collect();
        println!(
            "begun at the guess: the words are ready {:.0} ms before the silence ends (median), for a total of {:.0} ms, {} of {} under 1.5 s; ready-made first clauses: {}; prompt {:.0} tokens (median)",
            column(10),
            median(at_the_guess.clone()),
            at_the_guess.iter().filter(|total| **total < 1500.0).count(),
            rows.len(),
            rows.iter().filter(|r| r[6] == 0.0).count(),
            column(11)
        );
        println!("Kokoro on {threads} threads; the whole reply written in {:.0} ms (median); {cut_off} recordings cut off", median(dones));
        println!(
            "median ms: end of speech {:.0}, hear {:.0} (whole recording {:.0}), recall {:.0}, prompt read {:.0}, first word {:.0}, first clause {:.0}, voice {:.0}; total {:.0} now, {:.0} without the guess or openers; {under} of {} under 1.5 s; words remembered {:.0}",
            ms(END_OF_SPEECH),
            column(0),
            column(1),
            column(2),
            column(3),
            column(4),
            column(5),
            column(6),
            column(7),
            column(8),
            rows.len(),
            column(9)
        );
    }
}
