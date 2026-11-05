//! Labels for kept speech without anyone typing them. A bigger, slower Whisper hears each turn again, with what was
//! said just before and what Pebble knows about the person as context; where it and Pebble heard differently, the
//! Mind decides. A recognizer trained on the labels then has to hear those words with no context at all.

use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;
use serde_json::json;

use crate::ears::{RATE, read_wav, start_whisper_on, transcribe_on};
use crate::memory::{speech, store::Store, upkeep};
use crate::mind::Mind;
use crate::ollama::{Client, Message};

/// large-v3, under `models`: slower than Pebble's turbo, and it searches 5 ways through each piece.
pub const TEACHER: &str = "whisper/ggml-large-v3.bin";
pub const TEACHER_OPTIONS: &[&str] = &["--beam-size", "5"];
/// Away from Pebble's own whisper-server, so the two never mix.
pub const TEACHER_AT: &str = "http://127.0.0.1:8179";

// With context to go on, large-v3 turned a 1.9 s "Stop." into eleven words, and "No, say mm-hmm" into "No. Uh-huh."
// three times over.
const MOST_WORDS_A_SECOND: f32 = 4.0;

const CHOOSE: &str = "Listeners wrote down what someone said to Pebble, a small robot, each in their own way. Pick the version \
they most likely said. A name Pebble knows is more likely than a near miss of it, and a version with words that don't fit \
the moment, or more words than the time allows, was likely made up.";

/// What the teacher hears with: the person's profile, then what was said just before.
pub fn context(profile: &[String], before: &str) -> String {
    let mut context = profile.join(" ");
    if !before.is_empty() {
        context = format!("{context} {before}");
    }
    context.trim().to_string()
}

/// Whether Whisper made it up: more words than `seconds` of sound has time for, or one sentence three times.
pub fn made_up(text: &str, seconds: f32) -> bool {
    let sentences: Vec<Vec<String>> = text.split_terminator(['.', '?', '!']).map(plain).filter(|s| !s.is_empty()).collect();
    let repeated = sentences.iter().any(|s| sentences.iter().filter(|t| *t == s).count() >= 3);
    plain(text).len() as f32 > MOST_WORDS_A_SECOND * seconds || repeated
}

/// The label for `seconds` of speech from the versions heard of it, best first: the ones made up are dropped, and
/// where the rest disagree, the Mind picks one. It never writes its own, which joined two versions into one.
pub async fn choose(ollama: &Client, mind: &Mind, profile: &[String], before: &str, seconds: f32, versions: &[String]) -> Result<String> {
    #[derive(Deserialize)]
    struct Chosen {
        choice: usize,
    }
    let mut distinct: Vec<&String> = Vec::new();
    for version in versions {
        let words = plain(version);
        if !words.is_empty() && !made_up(version, seconds) && !distinct.iter().any(|kept| plain(kept) == words) {
            distinct.push(version);
        }
    }
    if distinct.len() < 2 {
        return Ok(distinct.first().map_or_else(String::new, |only| only.to_string()));
    }
    let known = profile.iter().map(|line| format!("- {line}")).collect::<Vec<_>>().join("\n");
    let listed = distinct.iter().enumerate().map(|(i, version)| format!("{}. {version:?}", i + 1)).collect::<Vec<_>>().join("\n");
    let asked = format!(
        "What Pebble knows about them:\n{known}\nPebble had just said: {before:?}\nThe recording lasts {seconds:.1} s.\nVersions:\n{listed}"
    );
    let schema = json!({
        "type": "object",
        "properties": { "choice": { "type": "integer", "minimum": 1, "maximum": distinct.len() } },
        "required": ["choice"],
        "additionalProperties": false,
    });
    let messages = [Message::system(CHOOSE.to_string()), Message::user(asked)];
    let generated = ollama.chat(&mind.model, &messages, &mind.opts(50, schema), |_| {}).await?;
    let chosen: Chosen = serde_json::from_str(generated.text.trim()).context("the Mind's choice wasn't the JSON asked for")?;
    Ok(distinct.get(chosen.choice.saturating_sub(1)).unwrap_or(&distinct[0]).to_string())
}

/// Labels every kept turn that has none yet, writing t<turn>.json beside its sound: what Pebble heard, the teacher's
/// two hearings, and the label. Returns how many it labelled, and in how many the label differs from what Pebble
/// heard. The teacher and the Mind together need about 13 GB, so Pebble mustn't be running.
pub async fn label_kept(store: &Store, ollama: &Client, mind: &Mind, models: &Path) -> Result<(usize, usize)> {
    let waiting = speech::unlabelled(store)?;
    if waiting.is_empty() {
        return Ok((0, 0));
    }
    let http = reqwest::Client::new();
    let _teacher = start_whisper_on(&http, &models.join(TEACHER), TEACHER_AT, TEACHER_OPTIONS).await?;
    let profile = upkeep::profile(store)?;
    let (mut labelled, mut changed) = (0, 0);
    for (turn, path) in waiting {
        let Some((heard, before)) = store.with_before(turn)? else {
            continue;
        };
        let sound = read_wav(&path)?;
        let seconds = sound.len() as f32 / RATE as f32;
        let plainly = transcribe_on(&http, TEACHER_AT, &sound, "").await?;
        let taught = transcribe_on(&http, TEACHER_AT, &sound, &context(&profile, &before)).await?;
        let label = unquoted(&choose(ollama, mind, &profile, &before, seconds, &[taught.clone(), plainly.clone(), heard.clone()]).await?);
        changed += usize::from(plain(&label) != plain(&heard));
        let written = json!({ "heard": heard, "teacher": plainly, "with_context": taught, "label": label });
        std::fs::write(path.with_extension("json"), serde_json::to_string_pretty(&written)?)?;
        labelled += 1;
    }
    Ok((labelled, changed))
}

/// Without quotation marks around the whole of it, which Whisper sometimes adds when it has context.
fn unquoted(text: &str) -> String {
    let inner = text.trim().strip_prefix(['"', '\u{201c}']).and_then(|rest| rest.strip_suffix(['"', '\u{201d}']));
    inner.filter(|inner| !inner.contains(['"', '\u{201c}', '\u{201d}'])).unwrap_or(text.trim()).to_string()
}

/// Lowercase words without punctuation, for comparing what was heard.
pub fn plain(text: &str) -> Vec<String> {
    text.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::ears::{start_whisper, transcribe};
    use crate::mind::{Abilities, Body};

    /// Words wrong against `truth`: substituted, left out or added, by edit distance over plain words.
    fn errors(truth: &str, heard: &str) -> usize {
        let (a, b) = (plain(truth), plain(heard));
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for i in 1..=a.len() {
            let mut diagonal = row[0];
            row[0] = i;
            for j in 1..=b.len() {
                let above = row[j];
                row[j] = (diagonal + usize::from(a[i - 1] != b[j - 1])).min(row[j - 1] + 1).min(above + 1);
                diagonal = above;
            }
        }
        row[b.len()]
    }

    #[test]
    fn spots_what_whisper_made_up() {
        assert!(made_up("that they are not the only things that can help you.", 1.9));
        assert!(made_up("No. Uh-huh. No. Uh-huh. No. Uh-huh.", 5.9));
        assert!(!made_up("Wait, wait, hold on.", 3.3));
        assert!(!made_up("Wait, wait. Wait.", 3.3), "twice is how people talk");
    }

    #[test]
    fn takes_off_quotes_around_the_whole_label() {
        assert_eq!(unquoted("\"Hi Pebble.\""), "Hi Pebble.");
        assert_eq!(unquoted("No, I want you to say, \"Mm-hmm.\""), "No, I want you to say, \"Mm-hmm.\"");
        assert_eq!(unquoted("\"Yes,\" she said, \"go.\""), "\"Yes,\" she said, \"go.\"");
    }

    #[test]
    fn counts_words_wrong() {
        assert_eq!(errors("Hi Pebble.", "Hi, baby."), 1);
        assert_eq!(errors("Wait, wait, hold on.", "wait hold on"), 1);
        assert_eq!(plain("Zuri.io? Don't."), ["zuri", "io", "don't"]);
    }

    /// The hearing test's phrases: what was said, and Pebble's line before it.
    fn phrases(root: &Path) -> Vec<(String, String, String)> {
        let source = std::fs::read_to_string(root.join("bench/src/hearing.rs")).unwrap();
        source
            .lines()
            .filter_map(|line| {
                let quoted: Vec<&str> = line.trim().strip_prefix("say(")?.split('"').skip(1).step_by(2).collect();
                (quoted.len() == 3).then(|| (quoted[0].to_string(), quoted[1].to_string(), quoted[2].to_string()))
            })
            .collect()
    }

    /// UKOO_CLIPS=<the hearing recordings> UKOO_DB=<a memory copy> cargo test --release -- --ignored the_teacher_hears_better
    /// --nocapture: words wrong for Pebble's own hearing and each way of labelling (needs Ollama and both Whisper models)
    #[tokio::test]
    #[ignore]
    async fn the_teacher_hears_better() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let clips = PathBuf::from(std::env::var("UKOO_CLIPS").expect("UKOO_CLIPS: the hearing recordings"));
        let store = Store::open(Path::new(&std::env::var("UKOO_DB").expect("UKOO_DB: a copy of a memory"))).unwrap();
        let profile = upkeep::profile(&store).unwrap();
        let phrases: Vec<(String, String, String, Vec<f32>)> = phrases(&root)
            .into_iter()
            .filter_map(|(id, said, before)| {
                let path = clips.join(format!("{id}.wav"));
                path.exists().then(|| (id, said, before, read_wav(&path).unwrap()))
            })
            .collect();
        let http = reqwest::Client::new();
        let mut heard = Vec::new();
        {
            let _turbo = start_whisper(&http, &root.join("models/whisper/ggml-large-v3-turbo.bin")).await.unwrap();
            for (_, _, _, sound) in &phrases {
                heard.push(transcribe(&http, sound, "").await.unwrap());
            }
        }
        let (mut plainly, mut taught) = (Vec::new(), Vec::new());
        {
            let teacher = root.join("models").join(TEACHER);
            let _teacher = start_whisper_on(&http, &teacher, TEACHER_AT, TEACHER_OPTIONS).await.unwrap();
            for (_, _, before, sound) in &phrases {
                plainly.push(transcribe_on(&http, TEACHER_AT, sound, "").await.unwrap());
                taught.push(transcribe_on(&http, TEACHER_AT, sound, &context(&profile, before)).await.unwrap());
            }
        }
        let ollama = Client::new("http://localhost:11434").unwrap();
        let mind = Mind::new(&ollama, "qwen3:14b", Body::Nothing, Abilities { hear: true, ..Abilities::default() }).await.unwrap();
        let mut chosen = Vec::new();
        for (i, (_, _, before, sound)) in phrases.iter().enumerate() {
            let versions = [taught[i].clone(), plainly[i].clone(), heard[i].clone()];
            chosen.push(choose(&ollama, &mind, &profile, before, sound.len() as f32 / RATE as f32, &versions).await.unwrap());
        }
        let words: usize = phrases.iter().map(|(_, said, _, _)| plain(said).len()).sum();
        for (label, got) in [("Pebble's turbo, nothing to go on", &heard), ("large-v3, beam 5", &plainly), ("large-v3, beam 5, with context", &taught), ("the label: made-up versions dropped, the Mind picks", &chosen)] {
            let wrong: usize = phrases.iter().zip(got.iter()).map(|((_, said, _, _), got)| errors(said, got)).sum();
            println!("{label}: {wrong} of {words} words wrong, {:.1}%", 100.0 * wrong as f64 / words as f64);
        }
        for (i, (id, said, _, sound)) in phrases.iter().enumerate() {
            println!("{id} {:.1} s {said:?}: {:?} | {:?} | {:?} | {:?}", sound.len() as f32 / RATE as f32, heard[i], plainly[i], taught[i], chosen[i]);
        }
    }
}
