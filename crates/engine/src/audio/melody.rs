//! How Fren's voice rises and falls. Kokoro's voice is sung again one vibration at a time (TD-PSOLA): lower, with
//! part of its rise and fall, held steady. Only the melody changes and nothing is added, so it sounds calm and like
//! neither a man nor a woman without grating: ring modulation, a vocoder's buzz and metal echoes all hurt the ear.
//! Each clause ends the way its punctuation says, since flattening Kokoro's melody flattened that too, and Kokoro
//! ends even its questions with a fall. A natural voice keeps Kokoro's sound, but for a question's end, sung again
//! the same way so it rises.

use std::f32::consts::{FRAC_1_SQRT_2, LN_2, PI, TAU};

/// What's done to the melody of each clause.
pub(crate) struct Melody {
    /// How much of the voice's own rise and fall stays.
    keep: f32,
    /// Semitones up or down.
    shift: f32,
    /// Milliseconds the pitch is smoothed over, which steadies it.
    smooth: f32,
    /// Milliseconds before a clause's last clear voice that its ending eases in over.
    ramp: f32,
    /// How much of the voice's own rise and fall gives way to the ending by its end.
    fade: f32,
}

/// Fren's voice, picked by ear: four rounds of samples for the voice, one for its endings.
pub(crate) const CALM: Melody = Melody { keep: 0.35, shift: -4.0, smooth: 60.0, ramp: 550.0, fade: 0.7 };
/// A natural voice's own melody, for bending only its ending (`Melody::bent`): its own fall gives way entirely.
pub(crate) const NATURAL: Melody = Melody { keep: 1.0, shift: 0.0, smooth: 10.0, ramp: 400.0, fade: 1.0 };

// The autocorrelation peaks at least this high in voiced speech.
const PERIODIC: f32 = 0.6;
// Toward the end the pitch follows over this many ms, so the ending isn't late.
const END_SMOOTH: f32 = 20.0;
// Kokoro's voice stays within this many semitones of a clause's middle; a reading further off is a lag two or three
// periods long, which the creak of a last syllable can make the strongest.
const RANGE: f32 = 10.0;
// Voice quieter than this share of the clause's loudest is the hum after its last word.
const FAINT: f32 = 0.25;
// Voice this periodic for 20 ms is clear: Kokoro breathes a question's last syllable out, and a rise there goes unheard.
const CLEAR: f32 = 0.8;

/// How a clause ends, from its punctuation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Ending {
    Question,
    Statement,
    /// A comma, colon or semicolon: more to come.
    Pause,
    Open,
}

impl Ending {
    /// From the marks after the clause's last word: one "?" among them makes a question, so "Really?!" rises too.
    pub(crate) fn of(clause: &str) -> Ending {
        let marks = clause.rsplit(char::is_alphanumeric).next().unwrap_or_default();
        if marks.contains('?') {
            Ending::Question
        } else if marks.contains(['.', '!', '\u{2026}']) {
            Ending::Statement
        } else if marks.contains([',', ';', ':']) {
            Ending::Pause
        } else {
            Ending::Open
        }
    }

    /// Where the voice ends up, in semitones from the clause's middle.
    fn semitones(self) -> f32 {
        match self {
            Ending::Question => 6.0,
            Ending::Statement => -4.5,
            Ending::Pause => 2.25,
            Ending::Open => 0.0,
        }
    }
}

impl Melody {
    /// `samples` at `rate` Hz, sung again to this melody and ending as `ending` says: the same length, with unvoiced
    /// sounds (s, f, t) as they were.
    pub(crate) fn apply(&self, samples: &[f32], rate: u32, ending: Ending) -> Vec<f32> {
        let rate = rate as f32;
        // A pitch reading every 5 ms.
        let hop = (rate / 200.0) as usize;
        let track = steady(&track(samples, rate, hop));
        let target = self.contour(&track, ending, end_of_voice(samples, hop, &track));
        soften(&repitch(samples, rate, hop, &track, &target), rate)
    }

    /// `samples` as they were, but for their last `ramp` ms of voice, sung again to end as `ending` says: a natural
    /// voice keeps its own sound.
    pub(crate) fn bent(&self, samples: &[f32], rate: u32, ending: Ending) -> Vec<f32> {
        let rate = rate as f32;
        let hop = (rate / 200.0) as usize;
        let mut track = steady(&track(samples, rate, hop));
        let last = end_of_voice(samples, hop, &track);
        let target = self.contour(&track, ending, last);
        // With no voiced readings before the ending, no vibration there is laid down again.
        for reading in &mut track[..last.saturating_sub((self.ramp / 5.0) as usize)] {
            reading.1 = 0.0;
        }
        repitch(samples, rate, hop, &track, &target)
    }

    /// The pitch to sing at, per reading: the voice's own around its middle, scaled, moved and smoothed, giving way to
    /// the ending over the `ramp` ms of voice up to reading `last`.
    fn contour(&self, track: &[(f32, f32)], ending: Ending, last: usize) -> Vec<f32> {
        let mut voiced: Vec<f32> = track.iter().filter(|t| t.1 > PERIODIC).map(|t| t.0.ln()).collect();
        voiced.sort_by(f32::total_cmp);
        let Some(&centre) = voiced.get(voiced.len() / 2) else {
            return Vec::new();
        };
        let (mut wanted, mut now) = (0.0f32, None);
        track
            .iter()
            .enumerate()
            .map(|(i, &(hz, periodic))| {
                // 0 in the body, easing to 1 at the end of the voice.
                let x = (1.0 - last.saturating_sub(i) as f32 * 5.0 / self.ramp).clamp(0.0, 1.0);
                let end = x * x * (3.0 - 2.0 * x);
                if periodic > PERIODIC {
                    let own = (12.0 * (hz.ln() - centre) / LN_2).clamp(-12.0, 12.0);
                    wanted = own * self.keep * (1.0 - self.fade * end) + ending.semitones() * end;
                }
                let follow = (-5.0 / (self.smooth + (END_SMOOTH - self.smooth) * end)).exp();
                let semitones = now.map_or(wanted, |was| follow * was + (1.0 - follow) * wanted);
                now = Some(semitones);
                (centre + (semitones + self.shift) * LN_2 / 12.0).exp()
            })
            .collect()
    }
}

/// Each `hop` of `x`: its pitch in Hz and how periodic it is, 0 to 1, from the autocorrelation of a copy at about 8 kHz,
/// read a second time within RANGE of the clause's middle.
fn track(x: &[f32], rate: f32, hop: usize) -> Vec<(f32, f32)> {
    let factor = ((rate / 8_000.0).round() as usize).max(1);
    let low_rate = rate / factor as f32;
    let (window, shortest, longest) = ((0.04 * low_rate) as usize, (low_rate / 400.0) as usize, (low_rate / 60.0) as usize);
    let low: Vec<f32> = x.chunks(factor).map(|c| c.iter().sum::<f32>() / c.len() as f32).collect();
    let loudest = low.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    // Each reading's autocorrelation by lag; none where it's too quiet to read.
    let rs: Vec<Vec<f32>> = (0..x.len() / hop + 1)
        .map(|frame| {
            let start = (frame * hop / factor).saturating_sub(window / 2);
            let Some(a) = low.get(start..start + window + longest) else {
                return Vec::new();
            };
            let energy: f32 = a[..window].iter().map(|s| s * s).sum();
            if (energy / window as f32).sqrt() <= 0.02 * loudest {
                return Vec::new();
            }
            (0..=longest)
                .map(|lag| {
                    if lag < shortest {
                        return 0.0;
                    }
                    let (mut both, mut later) = (0.0f32, 0.0f32);
                    for i in 0..window {
                        both += a[i] * a[i + lag];
                        later += a[i + lag] * a[i + lag];
                    }
                    both / (energy * later).sqrt().max(1e-9)
                })
                .collect()
        })
        .collect();
    let read = |shortest: usize, longest: usize| -> Vec<(f32, f32)> {
        rs.iter()
            .map(|r| {
                if r.is_empty() {
                    return (0.0, 0.0);
                }
                let best = (shortest..=longest).max_by(|&p, &q| r[p].total_cmp(&r[q])).unwrap_or(shortest);
                // A peak two or three periods long can beat the true one: the shortest lag nearly as periodic wins.
                let mut lag = best;
                for div in [2, 3] {
                    let part = best / div;
                    if part >= shortest + 2 {
                        let near = (part - 2..=part + 2).max_by(|&p, &q| r[p].total_cmp(&r[q])).unwrap_or(part);
                        if r[near] >= 0.9 * r[best] {
                            lag = near;
                        }
                    }
                }
                (low_rate / lag as f32, r[best])
            })
            .collect()
    };
    let first = read(shortest, longest);
    let mut voiced: Vec<f32> = first.iter().filter(|t| t.1 > PERIODIC).map(|t| t.0).collect();
    voiced.sort_by(f32::total_cmp);
    let Some(&middle) = voiced.get(voiced.len() / 2) else {
        return first;
    };
    let near = 2f32.powf(RANGE / 12.0);
    read(((low_rate / (middle * near)) as usize).max(shortest), ((low_rate * near / middle).ceil() as usize).min(longest))
}

/// The last reading of clear voice, so an ending lands where it's heard: not on the breath Kokoro ends a question
/// with, nor on the faint hum after it.
fn end_of_voice(x: &[f32], hop: usize, track: &[(f32, f32)]) -> usize {
    let loudness: Vec<f32> = (0..track.len())
        .map(|i| {
            let part = &x[(i * hop).saturating_sub(hop).min(x.len())..((i + 1) * hop).min(x.len())];
            (part.iter().map(|s| s * s).sum::<f32>() / part.len().max(1) as f32).sqrt()
        })
        .collect();
    let loudest = loudness.iter().fold(0.0f32, |m, &l| m.max(l));
    let clear = |i: usize| track[i].1 >= CLEAR && loudness[i] >= FAINT * loudest;
    (3..track.len()).rev().find(|&i| (i - 3..=i).all(clear)).or_else(|| track.iter().rposition(|t| t.1 > PERIODIC)).unwrap_or(0)
}

/// Each voiced reading replaced by the median of its voiced neighbours, so one an octave off can't make the voice jump.
fn steady(track: &[(f32, f32)]) -> Vec<(f32, f32)> {
    (0..track.len())
        .map(|i| {
            let (hz, periodic) = track[i];
            if periodic <= PERIODIC {
                return (hz, periodic);
            }
            let mut near: Vec<f32> =
                track[i.saturating_sub(3)..(i + 4).min(track.len())].iter().filter(|t| t.1 > PERIODIC).map(|t| t.0).collect();
            near.sort_by(f32::total_cmp);
            (near[near.len() / 2], periodic)
        })
        .collect()
}

/// Where each vibration of the voiced parts peaks, and its length in samples.
fn marks(x: &[f32], rate: f32, hop: usize, track: &[(f32, f32)]) -> Vec<(usize, usize)> {
    let reading = |i: usize| track[(i / hop).min(track.len() - 1)];
    let voiced = |i: usize| reading(i).1 > PERIODIC && reading(i).0 > 0.0;
    let period = |i: usize| ((rate / reading(i).0).round() as usize).max(1);
    let peak = |from: usize, to: usize| (from..to.min(x.len())).max_by(|&a, &b| x[a].total_cmp(&x[b]));
    let mut marks = Vec::new();
    let mut i = 0;
    while i < x.len() {
        if !voiced(i) {
            i += 1;
            continue;
        }
        let Some(mut m) = peak(i, i + period(i)) else { break };
        while voiced(m) && m + period(m) < x.len() {
            let p = period(m);
            marks.push((m, p));
            match peak(m + p * 8 / 10, m + p * 12 / 10) {
                Some(next) if next > m => m = next,
                _ => break,
            }
        }
        i = m + 1;
    }
    marks
}

/// The voiced parts sung again at `target` Hz (one per reading), one vibration at a time: each is cut out over two of
/// its periods and laid down where the new pitch puts it, so the length and the sound of the voice stay.
fn repitch(x: &[f32], rate: f32, hop: usize, track: &[(f32, f32)], target: &[f32]) -> Vec<f32> {
    let marks = marks(x, rate, hop, track);
    if target.is_empty() || marks.len() < 2 {
        return x.to_vec();
    }
    let (mut out, mut weight) = (vec![0.0f32; x.len()], vec![0.0f32; x.len()]);
    // Runs of marks about a period apart: one voiced stretch each.
    let mut runs: Vec<&[(usize, usize)]> = Vec::new();
    let mut start = 0;
    for k in 1..=marks.len() {
        if k == marks.len() || marks[k].0 - marks[k - 1].0 > marks[k - 1].1 * 3 / 2 {
            if k - start >= 2 {
                runs.push(&marks[start..k]);
            }
            start = k;
        }
    }
    for run in runs {
        let (mut at, mut j) = (run[0].0 as f32, 0);
        while at as usize <= run[run.len() - 1].0 {
            while j + 1 < run.len() && (run[j + 1].0 as f32 - at).abs() < (run[j].0 as f32 - at).abs() {
                j += 1;
            }
            let (m, p) = run[j];
            for k in 0..2 * p {
                if let (Some(from), Some(to)) = ((m + k).checked_sub(p), (at as usize + k).checked_sub(p))
                    && from < x.len()
                    && to < x.len()
                {
                    let w = 0.5 - 0.5 * (PI * k as f32 / p as f32).cos();
                    out[to] += x[from] * w;
                    weight[to] += w;
                }
            }
            at += rate / target[(at as usize / hop).min(target.len() - 1)].clamp(50.0, 600.0);
        }
    }
    // Where the copies overlap fully, theirs; toward a stretch's edges, fading into the original.
    (0..x.len())
        .map(|i| {
            let sure = (weight[i] / 0.7).min(1.0);
            sure * out[i] / weight[i].max(1e-6) + (1.0 - sure) * x[i]
        })
        .collect()
}

/// Without rumble under 60 Hz or anything sharp over 7.5 kHz.
fn soften(x: &[f32], rate: f32) -> Vec<f32> {
    let (mut low, mut high) = (Biquad::new(60.0, rate, false), Biquad::new(7_500.0, rate, true));
    x.iter().map(|&s| high.run(low.run(s))).collect()
}

/// A second-order low-pass or high-pass filter, Q 0.707, from the RBJ cookbook.
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
}

impl Biquad {
    fn new(hz: f32, rate: f32, low_pass: bool) -> Biquad {
        let w = TAU * hz / rate;
        let (cos, alpha) = (w.cos(), w.sin() / (2.0 * FRAC_1_SQRT_2));
        let a0 = 1.0 + alpha;
        let b =
            if low_pass { [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0] } else { [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0] };
        Biquad { b: b.map(|v| v / a0), a: [-2.0 * cos / a0, (1.0 - alpha) / a0], x: [0.0; 2], y: [0.0; 2] }
    }

    fn run(&mut self, s: f32) -> f32 {
        let y = self.b[0] * s + self.b[1] * self.x[0] + self.b[2] * self.x[1] - self.a[0] * self.y[0] - self.a[1] * self.y[1];
        self.x = [s, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 24_000;

    /// A voice-like sound: a buzz at `hz(t)` through a resonance at 700 Hz, like a vowel.
    fn vowel(seconds: f32, hz: impl Fn(f32) -> f32) -> Vec<f32> {
        let rate = RATE as f32;
        let mut phase = 0.0f32;
        let mut tract = Biquad::new(700.0, rate, true);
        (0..(seconds * rate) as usize)
            .map(|i| {
                phase += hz(i as f32 / rate) / rate;
                let pulse = if phase >= 1.0 {
                    phase -= 1.0;
                    1.0
                } else {
                    0.0
                };
                tract.run(pulse)
            })
            .collect()
    }

    /// The pitch of `x` by autocorrelation, independent of `track`: the first peak nearly as strong as the best, since a
    /// peak two periods long can edge past the true one.
    fn pitch(x: &[f32]) -> f32 {
        let rate = RATE as f32;
        let (shortest, longest) = ((rate / 400.0) as usize, (rate / 60.0) as usize);
        let window = x.len() - longest;
        let r: Vec<f32> = (0..=longest).map(|lag| x[..window].iter().zip(&x[lag..]).map(|(u, v)| u * v).sum()).collect();
        let best = r[shortest..].iter().fold(f32::MIN, |m, &v| m.max(v));
        let lag = (shortest + 1..longest).find(|&l| r[l] >= 0.9 * best && r[l] >= r[l - 1] && r[l] >= r[l + 1]).unwrap();
        rate / lag as f32
    }

    /// The pitch of each 40 ms in the middle of `x`.
    fn pitches(x: &[f32]) -> Vec<f32> {
        let (window, longest) = (960, (RATE / 60) as usize);
        (x.len() / 5..x.len() * 4 / 5 - window - longest).step_by(window).map(|start| pitch(&x[start..start + window + longest])).collect()
    }

    #[test]
    fn sings_lower_and_steadier_in_the_same_time() {
        // 200 Hz wavering 10% each way, three times a second: about 1.7 semitones up and down.
        let voice = vowel(1.0, |t| 200.0 * (1.0 + 0.1 * (TAU * 3.0 * t).sin()));
        let sung = CALM.apply(&voice, RATE, Ending::Open);
        assert_eq!(sung.len(), voice.len());
        let spread = |hz: &[f32]| (hz.iter().fold(0.0f32, |m, &h| m.max(h)) / hz.iter().fold(f32::MAX, |m, &h| m.min(h))).log2() * 12.0;
        let (before, after) = (pitches(&voice), pitches(&sung));
        let mut sorted = after.clone();
        sorted.sort_by(f32::total_cmp);
        let middle = sorted[sorted.len() / 2];
        let lowered = 200.0 * 2f32.powf(-4.0 / 12.0);
        assert!((middle / lowered - 1.0).abs() < 0.04, "sung at {middle:.0} Hz, wanted about {lowered:.0}");
        assert!(spread(&after) < 0.6 * spread(&before), "{:.1} semitones of rise and fall, from {:.1}", spread(&after), spread(&before));
    }

    #[test]
    fn leaves_unvoiced_sound_as_it_was() {
        let mut seed = 0x2545_f491u32;
        let hiss: Vec<f32> = (0..12_000)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed as f32 / u32::MAX as f32 - 0.5) * 0.2
            })
            .collect();
        assert_eq!(CALM.apply(&hiss, RATE, Ending::Statement), soften(&hiss, RATE as f32));
    }

    #[test]
    fn silence_and_scraps_pass_through() {
        assert!(CALM.apply(&vec![0.0; 4_800], RATE, Ending::Question).iter().all(|&s| s == 0.0));
        assert_eq!(CALM.apply(&[0.1; 50], RATE, Ending::Statement).len(), 50);
        assert!(CALM.apply(&[], RATE, Ending::Open).is_empty());
    }

    #[test]
    fn knows_a_clause_by_its_punctuation() {
        assert_eq!(Ending::of("Did you sleep well?"), Ending::Question);
        assert_eq!(Ending::of("He said \"really?\" "), Ending::Question);
        assert_eq!(Ending::of("Really?!"), Ending::Question);
        assert_eq!(Ending::of("You good? \u{1F605}"), Ending::Question);
        assert_eq!(Ending::of("That's the plan."), Ending::Statement);
        assert_eq!(Ending::of("Wow!"), Ending::Statement);
        assert_eq!(Ending::of("Skipping the gym is how it starts,"), Ending::Pause);
        assert_eq!(Ending::of("Two things:"), Ending::Pause);
        assert_eq!(Ending::of("and then"), Ending::Open);
    }

    #[test]
    fn ends_the_way_its_punctuation_says() {
        let rate = RATE as f32;
        // A steady vowel, then the silence Kokoro leaves after a clause.
        let mut voice = vowel(1.2, |_| 200.0);
        voice.extend(vec![0.0; (0.15 * rate) as usize]);
        let at = |x: &[f32], from: f32, to: f32| pitch(&x[(from * rate) as usize..(to * rate) as usize]);
        for (ending, low, high) in
            [(Ending::Question, 4.0, 7.0), (Ending::Statement, -6.0, -3.0), (Ending::Pause, 1.0, 3.0), (Ending::Open, -1.0, 1.0)]
        {
            let sung = CALM.apply(&voice, RATE, ending);
            let moved = 12.0 * (at(&sung, 1.04, 1.16) / at(&sung, 0.2, 0.5)).log2();
            assert!((low..=high).contains(&moved), "{ending:?} ended {moved:+.1} semitones from the middle");
        }
    }

    /// Pulses at `hz` through the vowel's resonance, pulse `n` as loud as `loudness(n)`.
    fn pulses(seconds: f32, hz: f32, loudness: impl Fn(usize) -> f32) -> Vec<f32> {
        let rate = RATE as f32;
        let mut tract = Biquad::new(700.0, rate, true);
        let period = rate / hz;
        (0..(seconds * rate) as usize)
            .map(|i| tract.run(if i as f32 % period < 1.0 { loudness((i as f32 / period) as usize) } else { 0.0 }))
            .collect()
    }

    fn hiss(seconds: f32, level: f32) -> Vec<f32> {
        let mut seed = 0x2545_f491u32;
        (0..(seconds * RATE as f32) as usize)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                (seed as f32 / u32::MAX as f32 - 0.5) * 2.0 * level
            })
            .collect()
    }

    #[test]
    fn a_natural_voice_changes_only_where_its_question_ends() {
        let rate = RATE as f32;
        // Falling 4 semitones over its second half, as Kokoro ends a question, then the silence after a clause.
        let mut voice = vowel(1.2, |t| 200.0 * 2f32.powf(-4.0 / 12.0 * ((t - 0.6) / 0.6).clamp(0.0, 1.0)));
        voice.extend(vec![0.0; (0.15 * rate) as usize]);
        let bent = NATURAL.bent(&voice, RATE, Ending::Question);
        assert_eq!(bent.len(), voice.len());
        let untouched = (0.7 * rate) as usize;
        assert_eq!(bent[..untouched], voice[..untouched], "Kokoro's own sound until the ending");
        assert_ne!(bent[untouched..], voice[untouched..]);
        let at = |x: &[f32], from: f32, to: f32| pitch(&x[(from * rate) as usize..(to * rate) as usize]);
        let rise = 12.0 * (at(&bent, 1.06, 1.16) / at(&bent, 0.2, 0.5)).log2();
        assert!(rise > 4.0, "ended {rise:+.1} semitones from the middle");
    }

    #[test]
    fn an_ending_lands_on_clear_voice_not_the_breath_or_hum_after_it() {
        let rate = RATE as f32;
        let hop = (rate / 200.0) as usize;
        let mut voice = vowel(0.8, |_| 200.0);
        let level = (voice.iter().map(|s| s * s).sum::<f32>() / voice.len() as f32).sqrt();
        voice.extend(hiss(0.15, level));
        voice.extend(vowel(0.2, |_| 300.0).iter().map(|s| s * 0.15));
        voice.extend(vec![0.0; (0.15 * rate) as usize]);
        let track = steady(&track(&voice, rate, hop));
        let at = end_of_voice(&voice, hop, &track) as f32 / 200.0;
        assert!((0.7..=0.8).contains(&at), "the voice ends {at:.3} s in");
        let hum = track.iter().rposition(|t| t.1 > PERIODIC).unwrap() as f32 / 200.0;
        assert!(hum > 0.95, "the hum, at {hum:.3} s, still reads as voice");
    }

    #[test]
    fn reads_a_creak_at_the_voices_own_pitch() {
        let rate = RATE as f32;
        // From 0.6 s each loud pulse is followed by two soft ones, so the sound repeats only every third period.
        let creak = pulses(0.9, 200.0, |n| if n < 120 || n % 3 == 0 { 1.0 } else { 0.35 });
        let readings = track(&creak, rate, (rate / 200.0) as usize);
        let late: Vec<f32> = readings[140..170].iter().filter(|r| r.1 > PERIODIC).map(|r| r.0).collect();
        assert!(late.len() > 20 && late.iter().all(|hz| (hz / 200.0 - 1.0).abs() < 0.05), "{late:?}");
    }

    #[test]
    fn hears_the_pitch_of_a_vowel() {
        let rate = RATE as f32;
        let readings = track(&vowel(0.5, |_| 150.0), rate, (rate / 200.0) as usize);
        let voiced: Vec<f32> = readings.iter().filter(|r| r.1 > PERIODIC).map(|r| r.0).collect();
        assert!(voiced.len() > readings.len() / 2, "{} of {} readings voiced", voiced.len(), readings.len());
        assert!(voiced.iter().all(|hz| (hz / 150.0 - 1.0).abs() < 0.03), "{voiced:?}");
    }
}
