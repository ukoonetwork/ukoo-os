//! How a word Kokoro's dictionary doesn't hold is said: a guess from its letters by a small model (Peter Reid's
//! graphemes_to_phonemes_en_us, Apache-2.0, a one-layer BART learned from misaki's own dictionaries, the ones Kokoro's
//! is made from), run here in plain Rust from its weights. It writes the same sounds the dictionary does.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

/// Where the model is in the models folder.
pub const MODEL: &str = "tts/graphemes-to-phonemes-en-us/model.safetensors";
// The letters it reads and the sounds it writes, numbered from 0; the first four are its pad, start, end and unknown.
const LETTERS: &str = "____AIOWYbdfhijklmnpstuvwz'-.BCDEFGHJKLMNPQRSTUVXZacegoqrxy";
const SOUNDS: &str = "____AIOWYbdfhijklmnpstuvwzæðŋɑɔəɛɜɡɪɹɾʃʊʌʒʔʤʧˈˌθᵊᵻ";
const START: usize = 1;
const END: usize = 2;
const UNKNOWN: usize = 3;
const WIDTH: usize = 128;
// Its positions are numbered from 2, as BART's are.
const OFFSET: usize = 2;
const LONGEST: usize = 64;
const EPSILON: f32 = 1e-5;

/// A layer's weights, as y = W x + b with W stored a row per output.
struct Linear {
    weight: Vec<f32>,
    bias: Vec<f32>,
    inputs: usize,
}

impl Linear {
    fn apply(&self, x: &[f32]) -> Vec<f32> {
        self.bias.iter().zip(self.weight.chunks_exact(self.inputs)).map(|(b, row)| b + dot(row, x)).collect()
    }
}

struct Norm {
    weight: Vec<f32>,
    bias: Vec<f32>,
}

impl Norm {
    fn apply(&self, x: &mut [f32]) {
        let mean = x.iter().sum::<f32>() / x.len() as f32;
        let variance = x.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / x.len() as f32;
        let scale = 1.0 / (variance + EPSILON).sqrt();
        for ((v, w), b) in x.iter_mut().zip(&self.weight).zip(&self.bias) {
            *v = (*v - mean) * scale * w + b;
        }
    }
}

struct Attention {
    q: Linear,
    k: Linear,
    v: Linear,
    out: Linear,
}

impl Attention {
    /// One query against keys and values already made, with BART's single head.
    fn attend(&self, query: &[f32], keys: &[Vec<f32>], values: &[Vec<f32>]) -> Vec<f32> {
        let scale = 1.0 / (WIDTH as f32).sqrt();
        let q: Vec<f32> = self.q.apply(query).iter().map(|v| v * scale).collect();
        let scores: Vec<f32> = keys.iter().map(|k| dot(&q, k)).collect();
        let most = scores.iter().copied().fold(f32::MIN, f32::max);
        let weights: Vec<f32> = scores.iter().map(|s| (s - most).exp()).collect();
        let total: f32 = weights.iter().sum();
        let mut mixed = vec![0.0; WIDTH];
        for (w, v) in weights.iter().zip(values) {
            for (m, x) in mixed.iter_mut().zip(v) {
                *m += w / total * x;
            }
        }
        self.out.apply(&mixed)
    }
}

struct FeedForward {
    up: Linear,
    down: Linear,
}

impl FeedForward {
    fn apply(&self, x: &[f32]) -> Vec<f32> {
        let up: Vec<f32> = self.up.apply(x).into_iter().map(gelu).collect();
        self.down.apply(&up)
    }
}

pub struct Guesser {
    embed: Vec<f32>,
    words: usize,
    encoder_positions: Vec<f32>,
    encoder_norm: Norm,
    encoder_attention: Attention,
    encoder_attention_norm: Norm,
    encoder_feed: FeedForward,
    encoder_feed_norm: Norm,
    decoder_positions: Vec<f32>,
    decoder_norm: Norm,
    decoder_attention: Attention,
    decoder_attention_norm: Norm,
    cross: Attention,
    cross_norm: Norm,
    decoder_feed: FeedForward,
    decoder_feed_norm: Norm,
    logits_bias: Vec<f32>,
    letters: HashMap<char, usize>,
    sounds: Vec<char>,
    /// Words guessed already: the same names come up again and again.
    kept: HashMap<String, Option<String>>,
}

impl Guesser {
    pub fn load(models: &Path) -> Result<Guesser> {
        let path = models.join(MODEL);
        let bytes = std::fs::read(&path).with_context(|| format!("no word guesser at {}", path.display()))?;
        let mut tensors = tensors(&bytes)?;
        let mut take = |name: &str| tensors.remove(name).with_context(|| format!("the word guesser has no {name}"));
        let mut linear = |name: &str| -> Result<Linear> {
            let weight = take(&format!("{name}.weight"))?;
            let bias = take(&format!("{name}.bias"))?;
            let inputs = weight.len() / bias.len();
            Ok(Linear { weight, bias, inputs })
        };
        let attention = |linear: &mut dyn FnMut(&str) -> Result<Linear>, name: &str| -> Result<Attention> {
            Ok(Attention {
                q: linear(&format!("{name}.q_proj"))?,
                k: linear(&format!("{name}.k_proj"))?,
                v: linear(&format!("{name}.v_proj"))?,
                out: linear(&format!("{name}.out_proj"))?,
            })
        };
        let e = "model.encoder.layers.0";
        let d = "model.decoder.layers.0";
        let encoder_attention = attention(&mut linear, &format!("{e}.self_attn"))?;
        let encoder_feed = FeedForward { up: linear(&format!("{e}.fc1"))?, down: linear(&format!("{e}.fc2"))? };
        let decoder_attention = attention(&mut linear, &format!("{d}.self_attn"))?;
        let cross = attention(&mut linear, &format!("{d}.encoder_attn"))?;
        let decoder_feed = FeedForward { up: linear(&format!("{d}.fc1"))?, down: linear(&format!("{d}.fc2"))? };
        let mut norm =
            |name: &str| -> Result<Norm> { Ok(Norm { weight: take(&format!("{name}.weight"))?, bias: take(&format!("{name}.bias"))? }) };
        let encoder_norm = norm("model.encoder.layernorm_embedding")?;
        let encoder_attention_norm = norm(&format!("{e}.self_attn_layer_norm"))?;
        let encoder_feed_norm = norm(&format!("{e}.final_layer_norm"))?;
        let decoder_norm = norm("model.decoder.layernorm_embedding")?;
        let decoder_attention_norm = norm(&format!("{d}.self_attn_layer_norm"))?;
        let cross_norm = norm(&format!("{d}.encoder_attn_layer_norm"))?;
        let decoder_feed_norm = norm(&format!("{d}.final_layer_norm"))?;
        let embed = take("model.shared.weight")?;
        let words = embed.len() / WIDTH;
        let logits_bias = take("final_logits_bias").unwrap_or_else(|_| vec![0.0; words]);
        let encoder_positions = take("model.encoder.embed_positions.weight")?;
        let decoder_positions = take("model.decoder.embed_positions.weight")?;
        if words < SOUNDS.chars().count() || logits_bias.len() != words {
            bail!("the word guesser's vocabulary isn't the one it was made with");
        }
        Ok(Guesser {
            embed,
            words,
            encoder_positions,
            encoder_norm,
            encoder_attention,
            encoder_attention_norm,
            encoder_feed,
            encoder_feed_norm,
            decoder_positions,
            decoder_norm,
            decoder_attention,
            decoder_attention_norm,
            cross,
            cross_norm,
            decoder_feed,
            decoder_feed_norm,
            logits_bias,
            letters: LETTERS.chars().enumerate().skip(4).map(|(i, c)| (c, i)).collect(),
            sounds: SOUNDS.chars().collect(),
            kept: HashMap::new(),
        })
    }

    /// The sounds of `word` as written, or None for a word with no letters it reads.
    pub fn sounds(&mut self, word: &str) -> Option<String> {
        if let Some(kept) = self.kept.get(word) {
            return kept.clone();
        }
        let guessed = self.guess(word);
        self.kept.insert(word.to_string(), guessed.clone());
        guessed
    }

    fn guess(&self, word: &str) -> Option<String> {
        let mut ids = vec![START];
        ids.extend(word.chars().map(|c| self.letters.get(&c).copied().unwrap_or(UNKNOWN)));
        ids.push(END);
        if ids.len() > LONGEST || ids[1..ids.len() - 1].iter().all(|&id| id == UNKNOWN) {
            return None;
        }
        let encoded = self.encode(&ids);
        let cross_keys: Vec<Vec<f32>> = encoded.iter().map(|h| self.cross.k.apply(h)).collect();
        let cross_values: Vec<Vec<f32>> = encoded.iter().map(|h| self.cross.v.apply(h)).collect();
        let (mut keys, mut values) = (Vec::new(), Vec::new());
        let mut said = String::new();
        let mut last = START;
        for at in 0..LONGEST - 1 {
            let mut h = self.embedded(last, &self.decoder_positions, at);
            self.decoder_norm.apply(&mut h);
            keys.push(self.decoder_attention.k.apply(&h));
            values.push(self.decoder_attention.v.apply(&h));
            let mut h = add(&h, &self.decoder_attention.attend(&h, &keys, &values));
            self.decoder_attention_norm.apply(&mut h);
            let mut h = add(&h, &self.cross.attend(&h, &cross_keys, &cross_values));
            self.cross_norm.apply(&mut h);
            let mut h = add(&h, &self.decoder_feed.apply(&h));
            self.decoder_feed_norm.apply(&mut h);
            let next = (0..self.words)
                .map(|id| (id, dot(&self.embed[id * WIDTH..(id + 1) * WIDTH], &h) + self.logits_bias[id]))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(END, |(id, _)| id);
            if next == END {
                break;
            }
            if next > UNKNOWN
                && let Some(sound) = self.sounds.get(next)
            {
                said.push(*sound);
            }
            last = next;
        }
        (!said.is_empty()).then_some(said)
    }

    /// The word's letters read by the encoder: one row of WIDTH for each.
    fn encode(&self, ids: &[usize]) -> Vec<Vec<f32>> {
        let embedded: Vec<Vec<f32>> = ids
            .iter()
            .enumerate()
            .map(|(at, &id)| {
                let mut h = self.embedded(id, &self.encoder_positions, at);
                self.encoder_norm.apply(&mut h);
                h
            })
            .collect();
        let keys: Vec<Vec<f32>> = embedded.iter().map(|h| self.encoder_attention.k.apply(h)).collect();
        let values: Vec<Vec<f32>> = embedded.iter().map(|h| self.encoder_attention.v.apply(h)).collect();
        embedded
            .iter()
            .map(|h| {
                let mut h = add(h, &self.encoder_attention.attend(h, &keys, &values));
                self.encoder_attention_norm.apply(&mut h);
                let mut h = add(&h, &self.encoder_feed.apply(&h));
                self.encoder_feed_norm.apply(&mut h);
                h
            })
            .collect()
    }

    fn embedded(&self, id: usize, positions: &[f32], at: usize) -> Vec<f32> {
        let token = &self.embed[id * WIDTH..(id + 1) * WIDTH];
        let position = &positions[(at + OFFSET) * WIDTH..(at + OFFSET + 1) * WIDTH];
        add(token, position)
    }
}

/// The float tensors in a safetensors file, by name.
fn tensors(bytes: &[u8]) -> Result<HashMap<String, Vec<f32>>> {
    let size = u64::from_le_bytes(bytes.get(..8).context("not a safetensors file")?.try_into()?) as usize;
    let header: serde_json::Value = serde_json::from_slice(bytes.get(8..8 + size).context("a safetensors header cut short")?)?;
    let data = &bytes[8 + size..];
    let mut tensors = HashMap::new();
    for (name, about) in header.as_object().context("a safetensors header that isn't an object")? {
        if name == "__metadata__" {
            continue;
        }
        if about["dtype"] != "F32" {
            bail!("{name} isn't 32-bit floats");
        }
        let (start, end) =
            (about["data_offsets"][0].as_u64().unwrap_or(0) as usize, about["data_offsets"][1].as_u64().unwrap_or(0) as usize);
        let raw = data.get(start..end).with_context(|| format!("{name} runs past the file"))?;
        tensors.insert(name.clone(), raw.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect());
    }
    Ok(tensors)
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn add(a: &[f32], b: &[f32]) -> Vec<f32> {
    a.iter().zip(b).map(|(x, y)| x + y).collect()
}

/// GELU with the error function, as the model was trained with.
fn gelu(x: f32) -> f32 {
    0.5 * x * (1.0 + erf(x / std::f32::consts::SQRT_2))
}

/// The error function, to within 1.5e-7 (Abramowitz and Stegun, 7.1.26).
fn erf(x: f32) -> f32 {
    let t = 1.0 / (1.0 + 0.327_591_1 * x.abs());
    let poly = t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152_1 + t * 1.061_405_4))));
    let value = 1.0 - poly * (-x * x).exp();
    if x < 0.0 { -value } else { value }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_error_function_is_close() {
        for (x, want) in [(0.0, 0.0), (0.5, 0.520_499_9), (1.0, 0.842_700_8), (-1.0, -0.842_700_8), (2.0, 0.995_322_3)] {
            assert!((erf(x) - want).abs() < 1e-6, "erf({x}) = {}", erf(x));
        }
    }

    #[test]
    fn its_letters_and_sounds_are_the_models() {
        // Its vocabulary is four more than the longer of the two, as its training script counts it.
        assert_eq!(4 + LETTERS.chars().count().max(SOUNDS.chars().count()), 63);
        assert_eq!((LETTERS.chars().count(), SOUNDS.chars().count()), (59, 50));
        assert!(SOUNDS.chars().skip(4).all(|c| !c.is_ascii_uppercase() || "AIOWY".contains(c)));
    }

    #[test]
    fn reads_a_safetensors_file() {
        let header = br#"{"a":{"dtype":"F32","shape":[2],"data_offsets":[0,8]},"__metadata__":{"format":"pt"}}"#;
        let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
        bytes.extend_from_slice(header);
        bytes.extend_from_slice(&1.5f32.to_le_bytes());
        bytes.extend_from_slice(&(-2.0f32).to_le_bytes());
        assert_eq!(tensors(&bytes).unwrap()["a"], vec![1.5, -2.0]);
    }

    /// UKOO_REFERENCE=<lines of a word and its sounds> cargo test --release -- --ignored guesses_as_transformers_does
    /// --nocapture: the guess for each word against what Hugging Face's transformers made with the same weights
    /// (`generate`, greedy), and how long a guess takes.
    #[test]
    #[ignore]
    fn guesses_as_transformers_does() {
        let guesser = Guesser::load(&crate::models_folder()).unwrap();
        let reference = std::fs::read_to_string(std::env::var("UKOO_REFERENCE").expect("UKOO_REFERENCE: words and sounds")).unwrap();
        let (mut same, mut words) = (0, 0);
        let started = std::time::Instant::now();
        for line in reference.lines() {
            let Some((word, want)) = line.split_once(' ') else { continue };
            words += 1;
            let got = guesser.guess(word).unwrap_or_default();
            if got == want.trim() {
                same += 1;
            } else {
                println!("{word}: {got} here, {want} in transformers");
            }
        }
        let each = started.elapsed().as_secs_f64() * 1000.0 / words.max(1) as f64;
        println!("{same} of {words} the same, {each:.2} ms a word");
        assert_eq!(same, words);
    }
}
