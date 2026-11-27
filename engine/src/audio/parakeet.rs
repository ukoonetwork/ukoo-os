//! What Fren hears: NVIDIA's Parakeet TDT 0.6B v2 (English, CC-BY-4.0), run inside the engine through sherpa-onnx.
//! It goes through sherpa-onnx's C interface rather than its Rust wrapper, because only the C result carries the chance
//! of each token, which tells Fren when it may have misheard a word.

use std::ffi::{CStr, CString};
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use sherpa_onnx_sys as sys;

use crate::audio::ears::{RATE, Transcript, unsure_words};

pub const MODEL: &str = "parakeet/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8";
const THREADS: i32 = 4;
// Parakeet is surer of itself than Whisper: below this chance its words were nearly always misheard. The README has
// the numbers.
const UNSURE: f64 = 0.7;

pub struct Parakeet {
    recognizer: *const sys::OfflineRecognizer,
}

// The C library lets one recognizer be used from any thread, one call at a time; the ears keep it behind a lock.
unsafe impl Send for Parakeet {}

impl Parakeet {
    pub fn load(models: &Path) -> Result<Parakeet> {
        let dir = models.join(MODEL);
        if !dir.join("encoder.int8.onnx").exists() {
            bail!("Parakeet isn't in {}", dir.display());
        }
        let path = |file: &str| CString::new(dir.join(file).to_string_lossy().into_owned()).context("a model path with a NUL in it");
        let (encoder, decoder, joiner, tokens) =
            (path("encoder.int8.onnx")?, path("decoder.int8.onnx")?, path("joiner.int8.onnx")?, path("tokens.txt")?);
        let (provider, kind, method) = (CString::new("cpu")?, CString::new("nemo_transducer")?, CString::new("greedy_search")?);
        // The C library takes a field left zero as not used, so only Parakeet's are set.
        let mut config: sys::OfflineRecognizerConfig = unsafe { std::mem::zeroed() };
        config.feat_config.sample_rate = RATE;
        config.feat_config.feature_dim = 80;
        config.model_config.transducer =
            sys::OfflineTransducerModelConfig { encoder: encoder.as_ptr(), decoder: decoder.as_ptr(), joiner: joiner.as_ptr() };
        config.model_config.tokens = tokens.as_ptr();
        config.model_config.num_threads = crate::mind::budget::Budget::here().hearing_threads(THREADS);
        config.model_config.provider = provider.as_ptr();
        config.model_config.model_type = kind.as_ptr();
        config.decoding_method = method.as_ptr();
        let recognizer = unsafe { sys::SherpaOnnxCreateOfflineRecognizer(&config) };
        if recognizer.is_null() {
            bail!("Parakeet didn't load from {}", dir.display());
        }
        Ok(Parakeet { recognizer })
    }

    /// What was said in `samples` (16 kHz), with the words Parakeet gave a low chance.
    pub fn hear(&self, samples: &[f32]) -> Result<Transcript> {
        let json = unsafe {
            let stream = sys::SherpaOnnxCreateOfflineStream(self.recognizer);
            sys::SherpaOnnxAcceptWaveformOffline(stream, RATE, samples.as_ptr(), samples.len() as i32);
            sys::SherpaOnnxDecodeOfflineStream(self.recognizer, stream);
            let raw = sys::SherpaOnnxGetOfflineStreamResultAsJson(stream);
            let json = (!raw.is_null()).then(|| CStr::from_ptr(raw).to_string_lossy().into_owned());
            if !raw.is_null() {
                sys::SherpaOnnxDestroyOfflineStreamResultJson(raw);
            }
            sys::SherpaOnnxDestroyOfflineStream(stream);
            json
        };
        transcript(&json.context("Parakeet gave no result")?)
    }
}

impl Drop for Parakeet {
    fn drop(&mut self) {
        unsafe { sys::SherpaOnnxDestroyOfflineRecognizer(self.recognizer) }
    }
}

/// Parakeet's result as the ears keep it: the words, and the ones under the chance of a mishearing.
fn transcript(json: &str) -> Result<Transcript> {
    #[derive(Deserialize)]
    struct Result {
        text: String,
        #[serde(default)]
        tokens: Vec<String>,
        #[serde(default)]
        ys_log_probs: Vec<f32>,
    }
    let heard: Result = serde_json::from_str(json).context("Parakeet's result didn't read")?;
    let text = heard.text.trim().to_string();
    let pieces = heard.tokens.iter().map(String::as_str).zip(heard.ys_log_probs.iter().map(|log| f64::from(log.exp())));
    let mut unsure = unsure_words(pieces, UNSURE);
    unsure.retain(|word| text.contains(word.as_str()));
    unsure.dedup();
    Ok(Transcript { text, unsure })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_words_and_the_unsure_ones() {
        // Parakeet's own result for one of the owner's recordings, "My name is Amara."
        let json = r#"{"lang": "", "emotion": "", "event": "", "text": " My name is Omara.", "timestamps": [], "durations": [],
            "tokens": [" M", "y", " n", "ame", " is", " O", "mar", "a", "."],
            "ys_log_probs": [-0.04, -0.001, -0.001, -0.001, -0.001, -1.02, -0.15, -0.21, -0.21], "words": []}"#;
        let heard = transcript(json).unwrap();
        assert_eq!((heard.text.as_str(), heard.unsure.as_slice()), ("My name is Omara.", ["Omara".to_string()].as_slice()));
        let sure = transcript(r#"{"text": " Be chatty today.", "tokens": [" Be", " ch", "at", "ty", " today", "."], "ys_log_probs": [-0.06, 0, -0.02, 0, -0.02, -0.06]}"#).unwrap();
        assert!(sure.unsure.is_empty());
        assert_eq!(transcript(r#"{"text": ""}"#).unwrap().text, "");
    }

    /// UKOO_DB=<a copy of a memory, its speech folder beside it> cargo test --release -- --ignored unsure_names
    /// --nocapture: each kept line heard again, and the words Parakeet was unsure of that look like names: how often
    /// Fren would ask for a spelling if it asked about each, and how many its facts and profile already hold.
    #[test]
    #[ignore]
    fn unsure_names() {
        use crate::memory::store::Store;
        use crate::memory::{speech, upkeep, words::everyday};

        let parakeet = Parakeet::load(&crate::models_folder()).unwrap();
        let store = Store::open(Path::new(&std::env::var("UKOO_DB").expect("UKOO_DB: a copy of a memory"))).unwrap();
        let now = jiff::Timestamp::now().as_second();
        let mut held: Vec<String> = upkeep::profile(&store).unwrap();
        for kind in ["fact", "preference"] {
            held.extend(store.current_facts(kind, now).unwrap().into_iter().map(|(_, text, ..)| text));
        }
        let held = held.join(" ").to_lowercase();
        let (mut lines, mut seconds, mut any_unsure, mut asks, mut new_asks) = (0, 0.0, 0, 0, 0);
        let mut names: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for piece in speech::newest_first(&store).unwrap() {
            let samples = piece.sound().unwrap();
            let heard = parakeet.hear(&samples).unwrap();
            (lines, seconds) = (lines + 1, seconds + samples.len() as f64 / RATE as f64);
            any_unsure += usize::from(!heard.unsure.is_empty());
            let first = heard.text.split_whitespace().next().unwrap_or("").trim_matches(|c: char| !c.is_alphanumeric());
            let named: Vec<&String> = heard
                .unsure
                .iter()
                .filter(|word| !everyday(&word.to_lowercase()) || (word.chars().next().is_some_and(char::is_uppercase) && *word != first))
                .collect();
            if named.is_empty() {
                continue;
            }
            asks += 1;
            let new: Vec<&&String> = named.iter().filter(|word| !held.contains(&word.to_lowercase())).collect();
            new_asks += usize::from(!new.is_empty());
            for word in &named {
                *names.entry(word.to_string()).or_default() += 1;
            }
            println!("c{} t{}: {:?} unsure {:?}, new to memory {:?}", piece.conversation, piece.turn, heard.text, heard.unsure, new);
        }
        let hours = seconds / 3600.0;
        println!(
            "{lines} lines, {:.0} min: {any_unsure} with an unsure word, {asks} with an unsure name ({:.1} an hour), {new_asks} with one \
             its memory doesn't hold ({:.1} an hour)",
            seconds / 60.0,
            asks as f64 / hours,
            new_asks as f64 / hours
        );
        let mut counted: Vec<_> = names.into_iter().collect();
        counted.sort_by_key(|(_, times)| std::cmp::Reverse(*times));
        println!("names: {counted:?}");
    }
}
