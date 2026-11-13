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
        config.model_config.num_threads = THREADS;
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
}
