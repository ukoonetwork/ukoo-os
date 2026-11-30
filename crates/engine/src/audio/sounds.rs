//! Fren's sounds besides its voice: the tones for listening and for stopping, the bip at a dash, the alarm before a
//! reminder, and a robot's laugh and sigh. All are made in code, so none copies a person, and each is quieter than the
//! voice.

use std::f32::consts::{PI, TAU};

// A laugh or a sigh peaks here, a little under Fren's voice.
const FLOURISH: f32 = 0.2;

/// The short rising tone for "I'm listening now".
pub(crate) fn beep(rate: u32) -> Vec<f32> {
    tone(rate, &[(660.0, 0.07), (990.0, 0.09)], 0.25)
}

/// The soft falling tone for "I've stopped listening".
pub(crate) fn soft_tone(rate: u32) -> Vec<f32> {
    tone(rate, &[(660.0, 0.12), (440.0, 0.18)], 0.12)
}

/// Two quick even notes where a dash breaks a sentence, neither rising nor falling, so never the listening or stop tone.
fn bip(rate: u32) -> Vec<f32> {
    tone(rate, &[(1175.0, 0.035), (0.0, 0.025), (1175.0, 0.035)], 0.12)
}

/// A dash as a beat of its own: a pause, the bip, a shorter pause; played straight between the words, the bip ran into them.
pub(crate) fn dash(rate: u32) -> Vec<f32> {
    let pause = |seconds: f32| vec![0.0; (seconds * rate as f32) as usize];
    [pause(0.25), bip(rate), pause(0.15)].concat()
}

/// Before a reminder's line: two runs of three quick bips, higher than the dash's, then a pause so the words don't run
/// into it.
pub(crate) fn alarm(rate: u32) -> Vec<f32> {
    let run = [(1760.0, 0.07), (0.0, 0.06), (1760.0, 0.07), (0.0, 0.06), (1760.0, 0.07)];
    let bips = tone(rate, &[&run[..], &[(0.0, 0.22)][..], &run[..]].concat(), 0.22);
    [bips, vec![0.0; (0.3 * rate as f32) as usize]].concat()
}

/// A giggle: one note falling from 740 to 587 Hz over 0.4 s, its pitch and loudness fluttering 14 times a second.
pub(crate) fn laugh(rate: u32) -> Vec<f32> {
    let (rate, seconds) = (rate as f32, 0.4f32);
    let mut phase = 0.0f32;
    let giggle = (0..(seconds * rate) as usize)
        .map(|i| {
            let t = i as f32 / rate;
            let flutter = (TAU * 14.0 * t).sin();
            phase += TAU * 740.0 * (587.0f32 / 740.0).powf(t / seconds) * 2f32.powf(1.2 * flutter / 12.0) / rate;
            let envelope = (PI / 2.0 * (t / 0.01).min(1.0)).sin() * (PI / 2.0 * ((seconds - t) / 0.08).clamp(0.0, 1.0)).sin();
            envelope * (0.7 + 0.3 * flutter) * (phase.sin() + 0.12 * (2.0 * phase).sin())
        })
        .collect();
    peaking(giggle, FLOURISH)
}

/// A sigh: air let out like a valve, its brightness falling from 1.8 kHz to 350 Hz over 0.9 s, over a faint hum sliding
/// from 196 to 165 Hz.
pub(crate) fn sigh(rate: u32) -> Vec<f32> {
    let (rate, seconds) = (rate as f32, 0.9f32);
    let n = (seconds * rate) as usize;
    let shape = |t: f32| if t < 0.09 { (PI / 2.0 * t / 0.09).sin() } else { (1.0 - (t - 0.09) / 0.91).max(0.0).powf(1.4) };
    let air = peaking(breath(rate, n, 1_800.0, 350.0, shape), 1.0);
    let mut phase = 0.0f32;
    let hum = (0..n).map(|i| {
        let t = i as f32 / rate;
        phase += TAU * 196.0 * (165.0f32 / 196.0).powf(t / seconds) / rate;
        let envelope = (PI / 2.0 * (t / 0.09).min(1.0)).sin() * (PI / 2.0 * ((seconds - t) / 0.4).clamp(0.0, 1.0)).sin();
        envelope * (phase.sin() + 0.2 * (2.0 * phase).sin())
    });
    peaking(air.iter().zip(hum).map(|(a, h)| a + 0.2 * h).collect(), FLOURISH)
}

/// Sine notes one after another, each faded in and out so it doesn't click.
fn tone(rate: u32, notes: &[(f32, f32)], volume: f32) -> Vec<f32> {
    let mut samples = Vec::new();
    for &(frequency, seconds) in notes {
        let n = (seconds * rate as f32) as usize;
        let fade = (rate as f32 * 0.01) as usize;
        samples.extend((0..n).map(|i| {
            let envelope = (i.min(n - i) as f32 / fade as f32).min(1.0);
            volume * envelope * (TAU * frequency * i as f32 / rate as f32).sin()
        }));
    }
    samples
}

/// `n` samples of noise, the same every time, whose brightness falls from `bright` to `dull` Hz, shaped by `envelope`
/// over the time from 0 to 1.
fn breath(rate: f32, n: usize, bright: f32, dull: f32, envelope: impl Fn(f32) -> f32) -> Vec<f32> {
    let mut seed = 0x9e37_79b9u32;
    let (mut low, mut floor) = (0.0f32, 0.0f32);
    (0..n)
        .map(|i| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
            let t = i as f32 / n as f32;
            low += (noise - low) * (1.0 - (-TAU * bright * (dull / bright).powf(t) / rate).exp());
            // Without the rumble under 150 Hz.
            floor += (low - floor) * (1.0 - (-TAU * 150.0 / rate).exp());
            (low - floor) * envelope(t)
        })
        .collect()
}

/// `samples` scaled so their loudest is `peak`.
fn peaking(samples: Vec<f32>, peak: f32) -> Vec<f32> {
    let loudest = samples.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-9);
    samples.into_iter().map(|s| s * peak / loudest).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn crossings(x: &[f32]) -> usize {
        x.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count()
    }

    fn roughness(x: &[f32]) -> f32 {
        x.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>() / x.iter().map(|s| s * s).sum::<f32>().max(1e-12)
    }

    #[test]
    fn every_sound_starts_and_ends_without_a_click() {
        for (name, sound) in [
            ("beep", beep(RATE)),
            ("soft tone", soft_tone(RATE)),
            ("bip", bip(RATE)),
            ("dash", dash(RATE)),
            ("alarm", alarm(RATE)),
            ("laugh", laugh(RATE)),
            ("sigh", sigh(RATE)),
        ] {
            assert!(sound.iter().all(|s| s.is_finite()), "{name}");
            let (first, last) = (sound[0].abs(), sound[sound.len() - 1].abs());
            assert!(first < 0.01 && last < 0.01, "{name} starts at {first} and ends at {last}");
        }
    }

    #[test]
    fn a_laugh_and_a_sigh_sit_under_the_voice() {
        for (sound, seconds) in [(laugh(RATE), 0.4), (sigh(RATE), 0.9)] {
            assert!((sound.len() as f32 / RATE as f32 - seconds).abs() < 0.001);
            assert!((sound.iter().fold(0.0f32, |m, s| m.max(s.abs())) - FLOURISH).abs() < 1e-6);
        }
    }

    #[test]
    fn a_bip_is_shorter_and_quieter_than_a_laugh() {
        let (bip, laugh) = (bip(RATE), laugh(RATE));
        assert!(bip.len() * 4 < laugh.len());
        assert!(bip.iter().fold(0.0f32, |m, s| m.max(s.abs())) < FLOURISH);
    }

    #[test]
    fn a_dash_pauses_then_bips_then_pauses_less() {
        let dash = dash(RATE);
        let sounding = |s: &f32| s.abs() > 1e-3;
        let before = dash.iter().position(sounding).unwrap() as f32 / RATE as f32;
        let after = (dash.len() - 1 - dash.iter().rposition(sounding).unwrap()) as f32 / RATE as f32;
        assert!(before > after && after > 0.1, "{before:.2} s before the bip, {after:.2} s after");
    }

    #[test]
    fn an_alarm_is_six_bips_then_room_for_the_words() {
        let alarm = alarm(RATE);
        // Parted by 20 ms of silence or more, so a wave passing through zero doesn't split a bip.
        let (gap, mut bips, mut quiet) = (RATE as usize / 50, 0, RATE as usize);
        for s in &alarm {
            if s.abs() > 1e-3 {
                bips += usize::from(quiet >= gap);
                quiet = 0;
            } else {
                quiet += 1;
            }
        }
        assert_eq!(bips, 6);
        assert!(quiet as f32 / RATE as f32 >= 0.25, "{:.2} s before the words", quiet as f32 / RATE as f32);
    }

    #[test]
    fn a_laugh_falls_and_a_sigh_dulls() {
        let laugh = laugh(RATE);
        let tenth = RATE as usize / 10;
        assert!(crossings(&laugh[..tenth]) > crossings(&laugh[laugh.len() - tenth..]), "the giggle should fall in pitch");
        let sigh = sigh(RATE);
        let fifth = RATE as usize / 5;
        assert!(
            roughness(&sigh[tenth..tenth + fifth]) > 2.0 * roughness(&sigh[sigh.len() - fifth..]),
            "the air should lose its brightness"
        );
    }
}
