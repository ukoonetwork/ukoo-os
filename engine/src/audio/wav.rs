//! The WAV format Pebble keeps and sends sound in: 16-bit mono at 16 kHz.

#[cfg(test)]
use std::path::Path;

#[cfg(test)]
use anyhow::Context;
use anyhow::{Result, bail};

use crate::audio::ears::RATE;

/// A 16-bit mono WAV file's samples. Only tests read sound straight from a file: Pebble reads its own through its
/// memory's files, which may be sealed.
#[cfg(test)]
pub(crate) fn read_wav(path: &Path) -> Result<Vec<f32>> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    samples(&bytes).with_context(|| format!("reading {}", path.display()))
}

/// A 16-bit mono WAV's samples, from its bytes.
pub(crate) fn samples(bytes: &[u8]) -> Result<Vec<f32>> {
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into()?) as usize;
        if &bytes[at..at + 4] == b"data" {
            let data = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
            return Ok(data.chunks_exact(2).map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0).collect());
        }
        at += 8 + size + (size & 1);
    }
    bail!("there's no sound in it")
}

/// 16-bit mono WAV at 16 kHz, the format whisper-server reads.
pub(crate) fn wav(samples: &[f32]) -> Vec<u8> {
    let bytes = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&(RATE as u32).to_le_bytes());
    wav.extend_from_slice(&(RATE as u32 * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&bytes.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&((sample.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    wav
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_back_what_it_writes() {
        let sound = [0.0, 0.5, -0.5, 0.25];
        let back = samples(&wav(&sound)).unwrap();
        assert_eq!(back.len(), sound.len());
        assert!(back.iter().zip(sound).all(|(a, b)| (a - b).abs() < 1e-3));
        assert!(samples(b"RIFF\0\0\0\0WAVE").is_err(), "no data chunk");
    }
}
