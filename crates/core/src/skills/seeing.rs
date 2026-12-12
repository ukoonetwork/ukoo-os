//! Whether the words ask to see something, and what: a map, a picture, or a drawing of a thing rather than a board of the
//! talk's words.

use super::{DRAW, SKETCH, STRUCTURES, ShowKind, Skill, asked_to_draw, asks_for_a_drawing};
use crate::text::{self, says_any};

// Asking to see something: "show me…", "what does it look like?", "can I see it?". Asked to draw, it shows a drawing
// (`asks_for_a_drawing`).
const SEEING: &[&str] = &[
    "show",
    "picture",
    "pictures",
    "pic",
    "pics",
    "photo",
    "photos",
    "photograph",
    "photographs",
    "image",
    "images",
    "map",
    "maps",
    "diagram",
    "diagrams",
    "look like",
    "looks like",
    "see it",
    "see them",
    "see one",
    "can i see",
    "screen",
    "display",
    "pull up",
];

/// Whether a skill is a map or a picture nobody asked to see: finding one sends its name online, so it goes only when the
/// words ask to see something or answer Fren's question offering to. The camera's photo stays here, for sight to decide.
pub fn unasked_show(skill: &Skill, said: &str, offer: Option<&str>) -> bool {
    matches!(skill, Skill::Show { kind: ShowKind::Map | ShowKind::Image, .. }) && !asked_to_see(said, offer)
}

/// The words ask to see something, or answer Fren's last line asking about one. The question needn't end the line: "What
/// part of Kenya? I couldn't find a map of Kenya." then "Nairobi." asks for a map.
fn asked_to_see(said: &str, offer: Option<&str>) -> bool {
    let offers = |last: &str| says_any(last, SEEING) || says_any(last, &["draw"]);
    says_any(said, SEEING) || asks_for_a_drawing(said) || offer.is_some_and(|last| last.contains('?') && offers(last))
}

// What a map or a picture is called in "a map of Mombasa", "some pictures of the Simien Mountains".
const SHOWN: &[(&str, ShowKind)] = &[
    ("map", ShowKind::Map),
    ("maps", ShowKind::Map),
    ("picture", ShowKind::Image),
    ("pictures", ShowKind::Image),
    ("photo", ShowKind::Image),
    ("photos", ShowKind::Image),
    ("image", ShowKind::Image),
    ("images", ShowKind::Image),
    ("pic", ShowKind::Image),
    ("pics", ShowKind::Image),
    ("diagram", ShowKind::Image),
    ("diagrams", ShowKind::Image),
];
// After the thing's name, these start the rest of the sentence: "a map of Kenya for you", "pictures of it so I can see".
const AFTER_THE_THING: &[&str] = &["for", "please", "now", "so", "and", "because", "if", "when", "that", "which", "to", "instead"];
// A map or picture of these is of what the talk was about, which only the Mind can name, or of someone in the room, which
// is the camera's.
const POINTING: &[&str] =
    &["it", "that", "this", "them", "these", "those", "there", "here", "one", "me", "us", "you", "yourself", "myself", "him", "her"];

/// The map or picture asked for, when the Mind's reply has none: of what the words name ("Show me a map of Africa."), or
/// else what Fren said it would show ("Let me find some pictures of the Simien Mountains."). The Mind promised one and
/// didn't call it 4 times in 172 turns of one talk.
pub fn promised_show(said: &str, offer: Option<&str>, say: &str) -> Option<(ShowKind, String)> {
    if !asked_to_see(said, offer) {
        return None;
    }
    shown_thing(said).or_else(|| shown_thing(say))
}

/// The first "<map or picture> of <thing>" in the text, the thing up to the end of its clause, at most six words.
fn shown_thing(text: &str) -> Option<(ShowKind, String)> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let bare = |word: &str| word.trim_matches(|c: char| !c.is_alphanumeric()).to_ascii_lowercase();
    let at = (0..words.len().saturating_sub(2)).find(|&i| {
        !words[i].ends_with([',', '.', '?', '!', ';'])
            && SHOWN.iter().any(|(name, _)| bare(words[i]) == *name)
            && bare(words[i + 1]) == "of"
    })?;
    let kind = SHOWN.iter().find(|(name, _)| bare(words[at]) == *name)?.1;
    let mut thing = Vec::new();
    for &word in &words[at + 2..] {
        if AFTER_THE_THING.contains(&bare(word).as_str()) || thing.len() == 6 {
            break;
        }
        let ends = word.ends_with([',', '.', '?', '!', ';', ':']);
        thing.push(word.trim_end_matches([',', '.', '?', '!', ';', ':']));
        if ends {
            break;
        }
    }
    let thing = thing.join(" ");
    (!thing.is_empty() && !POINTING.contains(&bare(&thing).as_str())).then_some((kind, thing))
}

// Skipped between "sketch" and what to sketch: "sketch for me the um diagram of H2O".
const BEFORE_THE_THING: &[&str] = &["me", "us", "for", "of", "the", "a", "an", "um", "uh", "er", "just", "quickly", "quick", "like"];
// What only a board of the talk's words can draw: "sketch it", "draw what we've got", "sketch out our plan", a mind map.
const THE_TALK: &[&str] = &[
    "it",
    "this",
    "that",
    "these",
    "those",
    "them",
    "what",
    "out",
    "up",
    "our",
    "my",
    "your",
    "we",
    "we've",
    "ideas",
    "idea",
    "notes",
    "summary",
    "list",
    "board",
    "whiteboard",
    "mind",
    "talk",
    "conversation",
    "something",
    "anything",
];
// End what to sketch: "sketch an atom for me", "sketch the nucleus please".
const AFTER_THE_DRAWING: &[&str] =
    &["please", "for", "and", "so", "but", "then", "okay", "ok", "can", "could", "would", "now", "with", "on"];

/// What a thing to draw is, when the words ask Fren to sketch or draw one rather than the talk: "sketch the nucleus",
/// "a diagram of H2O", "draw me a mango". A board of words got "H2O is the chemical formula" when the molecule was wanted.
/// None for the talk's sketches, a plan or a project's layout ("draw me an ideal Rust project"), or no sketch at all.
pub fn sketch_of_a_thing(said: &str) -> Option<String> {
    let words = text::words(said);
    let drawing = |word: &str| SKETCH.contains(&word) || DRAW.contains(&word) || word == "diagram";
    (0..words.len()).filter(|&i| drawing(&words[i].lower) && asked_to_draw(&words, i)).find_map(|i| {
        if words[i].ends_sentence {
            return None;
        }
        let mut thing: Vec<&str> = Vec::new();
        for after in &words[i + 1..] {
            // A thing runs on past a comma: "the structure, molecular structure of hydrogen".
            let (word, ends) = (after.lower.as_str(), after.ends_sentence);
            if thing.is_empty() && BEFORE_THE_THING.contains(&word) {
                if ends {
                    break;
                }
                continue;
            }
            // Another "sketch" starts its own ask, found next.
            if SKETCH.contains(&word) || DRAW.contains(&word) || AFTER_THE_DRAWING.contains(&word) || thing.len() == 8 {
                break;
            }
            thing.push(word);
            if ends {
                break;
            }
        }
        a_thing(&thing)
    })
}

/// The words after "sketch" as a thing to look up, or none when they're the talk's or a structure that isn't of a thing.
fn a_thing(words: &[&str]) -> Option<String> {
    if words.is_empty() || words.iter().any(|word| THE_TALK.contains(word)) {
        return None;
    }
    let of_a_thing = |k: usize| words.get(k + 1) == Some(&"of") && k + 2 < words.len();
    let structures: Vec<usize> = (0..words.len()).filter(|&k| STRUCTURES.contains(&words[k])).collect();
    if !structures.is_empty() && !structures.iter().any(|&k| of_a_thing(k)) {
        return None;
    }
    // "a diagram of H2O" is looked up as H2O; "the molecular structure of H2O" as it is.
    let start = match words {
        [first, "of", ..] if matches!(*first, "diagram" | "drawing" | "picture" | "sketch") => 2,
        _ => 0,
    };
    Some(words[start..].join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_or_a_picture_goes_only_when_asked_to_see() {
        let picture = Skill::Show { kind: ShowKind::Image, query: Some("Lalibela".into()) };
        let map = Skill::Show { kind: ShowKind::Map, query: Some("Lalibela".into()) };
        for asked in [
            "Show me Lalibela.",
            "Can you share pictures?",
            "What does it look like?",
            "Can I see the churches?",
            "Pull up a map of it.",
            "Put a photo of a zebra on the screen.",
            "Look up the tallest building in Africa and show me a picture.",
            "Draw me a cat.",
        ] {
            assert!(!unasked_show(&picture, asked, None) && !unasked_show(&map, asked, None), "{asked}");
        }
        for unasked in [
            "Where is Lalibela?",
            "Tell me about its churches.",
            "Look up the tallest building in Africa.",
            "I see.",
            "Look up Tesla's new Reality View. How does it draw the street in 3D while the car drives?",
        ] {
            assert!(unasked_show(&picture, unasked, None) && unasked_show(&map, unasked, None), "{unasked}");
        }
        // A yes to Fren's question offering one, the Mind's own or the engine's.
        assert!(!unasked_show(&map, "Yes please.", Some("It's in northern Ethiopia. Want me to show you a map?")));
        assert!(!unasked_show(&picture, "Go on.", Some("Want me to draw it?")));
        assert!(!unasked_show(&picture, "Sure.", Some("They're cut from the rock. Want to see it?")));
        assert!(unasked_show(&map, "Yes please.", Some("Want me to tell you more?")), "an offer of something else");
        assert!(unasked_show(&map, "Thanks.", Some("Here's a map of Lalibela.")), "no offer");
        assert!(!unasked_show(&Skill::Show { kind: ShowKind::Camera, query: None }, "What's in front of you?", None), "sight's");
        assert!(!unasked_show(&Skill::Sleep {}, "Goodnight.", None));
    }

    #[test]
    fn an_answer_to_a_map_question_asks_for_the_map() {
        let map = Skill::Show { kind: ShowKind::Map, query: Some("Nairobi".into()) };
        // A failed map's line came after the question.
        // holds_up_in_talk: an ask for a diagram got "Want to see it?" twice.
        let heart = Skill::Show { kind: ShowKind::Image, query: Some("heart chambers".into()) };
        assert!(!unasked_show(&heart, "Can you share a diagram of the heart's chambers?", None));
        let asked = "Sure, let me show you a map of Kenya. What part of Kenya are you most interested in? I couldn't find a map of Kenya.";
        assert!(!unasked_show(&map, "Nairobi.", Some(asked)));
    }

    #[test]
    fn a_promised_map_or_picture_is_shown() {
        let show = |kind, query: &str| Some((kind, query.to_string()));
        assert_eq!(promised_show("So you can't show me the map of Kenya. Map of Africa.", None, "Sure."), show(ShowKind::Map, "Kenya"));
        assert_eq!(promised_show("Can you show me a map of Mombasa? Map of Kenya actually.", None, ""), show(ShowKind::Map, "Mombasa"));
        assert_eq!(
            promised_show("Can you share pictures?", None, "Let me find some beautiful pictures of the Simien Mountains for you."),
            show(ShowKind::Image, "the Simien Mountains")
        );
        assert_eq!(promised_show("Show me.", None, "Let me show you a map of Nairobi, Kenya."), show(ShowKind::Map, "Nairobi"));
        assert_eq!(promised_show("show me picture of an Huawei ai", None, "Sure."), show(ShowKind::Image, "an Huawei ai"));
        assert_eq!(
            promised_show("Can you share a diagram of the heart's chambers?", None, "Sure, here's a diagram."),
            show(ShowKind::Image, "the heart's chambers")
        );
        assert_eq!(
            promised_show("Yeah.", Some("Want to see a map of Lalibela?"), "Here's a map of Lalibela."),
            show(ShowKind::Map, "Lalibela")
        );
        for (said, say) in [
            ("Where is Mombasa?", "Let me show you a map of Mombasa."),
            ("Show me.", "Here it is."),
            ("Show me a map of it.", "Sure."),
            ("Show me the map.", "Okay."),
            ("Map, of course.", ""),
            ("Take a picture of me.", "Let me look."),
        ] {
            assert_eq!(promised_show(said, None, say), None, "{said} / {say}");
        }
    }

    #[test]
    fn a_sketch_of_a_thing_is_told_from_the_talk_s() {
        for (said, thing) in [
            ("Can you sketch. Can you sketch an atom for me? Okay, can you sketch sketch the nucleus?", "atom"),
            ("Can you can you sketch for me the um diagram of H2O?", "h2o"),
            ("Go on, sketch the molecular structure. Sketch the molecular structure of H2O.", "molecular structure of h2o"),
            ("Can you sketch the structure, molecular structure of hydrogen?", "structure molecular structure of hydrogen"),
            ("Draw me a mango.", "mango"),
            ("Show me a diagram of the heart.", "heart"),
            ("Could you sketch the nucleus of an atom please", "nucleus of an atom"),
            ("Can you do a quick sketch of the heart?", "heart"),
            ("Look up the Nile and draw the delta.", "delta"),
        ] {
            assert_eq!(sketch_of_a_thing(said).as_deref(), Some(thing), "{said}");
        }
        for said in [
            "Can you sketch it? Draw it.",
            "Sketch out the plan for the weekend.",
            "Can you sketch that?",
            "Draw what we've got so far.",
            "can you draw me an ideal boiler plate rust project?",
            "Sketch a mind map of our ideas.",
            "Sketch the architecture of our app.",
            "Put it on the board.",
            "I'll sketch it on paper later.",
            "I want to see the molecular bond, the molecular structure.",
            "Sketch the plan.",
            "Look up Tesla's new Reality View. How does it draw the street in 3D while the car drives?",
            "I'm drawing a picture for my niece.",
        ] {
            assert_eq!(sketch_of_a_thing(said), None, "{said}");
        }
    }
}
