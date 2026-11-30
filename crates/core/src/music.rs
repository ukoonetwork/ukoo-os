//! Fren's take on the music playing, when it's asked: whether a line is about the music, and what the Mind is told the
//! sound model heard in the room's last 10 s (contract v2.24). Listening and the model are the engine's.

use std::ops::RangeInclusive;

use crate::text::says_any;

// "Track" and "beat" alone are everyday words ("keep track", "that beats me"), so they count only after "this" or "the".
const ABOUT_MUSIC: &[&str] = &[
    "song",
    "songs",
    "music",
    "tune",
    "lyrics",
    "singer",
    "singing",
    "rapper",
    "melody",
    "playlist",
    "genre",
    "this track",
    "the track",
    "this beat",
    "the beat",
    "this jam",
    "who sings",
    "what's playing",
    "whats playing",
    "what is playing",
];

// The sound model's classes are AudioSet's, by their index in its class_labels_indices.csv.
const MUSIC: usize = 137;
const SINGING: usize = 27;
const VOICES: [(usize, &str); 5] =
    [(32, "a man singing"), (33, "a woman singing"), (34, "a child singing"), (36, "someone rapping"), (28, "a choir")];
const INSTRUMENTS: RangeInclusive<usize> = 140..=215;
// Genres, kinds and moods of music; "Song" and "Background music" say nothing about it.
const KINDS: RangeInclusive<usize> = 216..=282;
const SAYS_NOTHING: [usize; 2] = [266, 267];
// The README has why these chances.
const PLAYING: f32 = 0.3;
const NAMED: f32 = 0.2;

/// Whether `said` is about music, so a note says what Fren hears playing.
pub fn about(said: &str) -> bool {
    says_any(said, ABOUT_MUSIC)
}

/// What the Mind is told it hears, from the sound model's classes over the room's last 10 s: (index, name, chance).
pub fn note(heard: &[(usize, String, f32)]) -> String {
    let chance = |index: usize| heard.iter().find(|(i, ..)| *i == index).map_or(0.0, |(.., p)| *p);
    if chance(MUSIC) < PLAYING {
        return "(No music can be heard right now.)".to_string();
    }
    let named = |range: RangeInclusive<usize>, most: usize| -> Vec<String> {
        let mut found: Vec<&(usize, String, f32)> =
            heard.iter().filter(|(i, _, p)| range.contains(i) && !SAYS_NOTHING.contains(i) && *p >= NAMED).collect();
        found.sort_by(|a, b| b.2.total_cmp(&a.2));
        found.into_iter().take(most).map(|(_, name, _)| lowered(name)).collect()
    };
    let voice = VOICES
        .iter()
        .filter(|(i, _)| chance(*i) >= NAMED)
        .max_by(|a, b| chance(a.0).total_cmp(&chance(b.0)))
        .map(|(_, voice)| voice.to_string())
        .or_else(|| (chance(SINGING) >= NAMED).then(|| "someone singing".to_string()));
    let kinds = named(KINDS, 2);
    let mut parts: Vec<String> = Vec::new();
    if !kinds.is_empty() {
        parts.push(format!("it sounds like {}", kinds.join(" or ")));
    }
    parts.extend(voice);
    parts.extend(named(INSTRUMENTS, 1).into_iter().map(|instrument| format!("with {instrument}")));
    let what = if parts.is_empty() { String::new() } else { format!(": {}", parts.join(", ")) };
    format!(
        "(Music is playing{what}. That's all you can hear of it: you can't tell which song it is or who it's by, so never \
         name one. Say what you make of how it sounds.)"
    )
}

/// A class's name inside a sentence: "Music of Africa" as "music of Africa".
fn lowered(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map(|first| first.to_lowercase().chain(chars).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heard(classes: &[(usize, &str, f32)]) -> Vec<(usize, String, f32)> {
        classes.iter().map(|(i, name, p)| (*i, name.to_string(), *p)).collect()
    }

    #[test]
    fn knows_when_a_line_is_about_the_music() {
        for about in [
            "What do you think of this song?",
            "Do you like the music?",
            "Who sings this?",
            "What's playing?",
            "Turn the beat up.",
            "This track is fire.",
            "I love these lyrics.",
        ] {
            assert!(super::about(about), "{about}");
        }
        for not in ["Keep track of my day.", "I'm playing football later.", "What time is it?", "That beats me.", "Track my package."] {
            assert!(!super::about(not), "{not}");
        }
    }

    #[test]
    fn says_what_it_hears_and_never_a_name() {
        let hip_hop = note(&heard(&[(137, "Music", 0.85), (217, "Hip hop music", 0.55), (36, "Rapping", 0.5), (164, "Drum", 0.35)]));
        assert!(hip_hop.starts_with("(Music is playing: it sounds like hip hop music, someone rapping, with drum."), "{hip_hop}");
        assert!(hip_hop.contains("never name one"));
        let africa =
            note(&heard(&[(137, "Music", 0.9), (256, "Music of Africa", 0.4), (257, "Afrobeat", 0.45), (32, "Male singing", 0.5)]));
        assert!(africa.contains("it sounds like afrobeat or music of Africa, a man singing."), "{africa}");
        let song = note(&heard(&[(137, "Music", 0.6), (266, "Song", 0.7), (27, "Singing", 0.4)]));
        assert!(song.starts_with("(Music is playing: someone singing."), "\"Song\" says nothing: {song}");
        assert!(note(&heard(&[(137, "Music", 0.5)])).starts_with("(Music is playing. That's all"));
    }

    #[test]
    fn says_so_when_no_music_plays() {
        assert_eq!(note(&[]), "(No music can be heard right now.)");
        assert_eq!(
            note(&heard(&[(0, "Speech", 0.9), (137, "Music", 0.12), (217, "Hip hop music", 0.3)])),
            "(No music can be heard right now.)"
        );
    }
}
