//! How Fren's voice says a clause: its words as the sounds Kokoro reads, in misaki's phonemes (the ones Kokoro learned
//! from), with no espeak-ng, which is GPL. Numbers and symbols become words first (`spoken`); each word then comes from
//! Kokoro's own dictionary, from its stem there ("cats" from "cat"), as letters ("USA"), or from a guess the engine
//! makes for a word the dictionary doesn't hold.
//!
//! `TAUS`, `small_word`, `with_s`, `with_ed`, `with_ing` and `apply_stress` follow misaki's `en.py` (Copyright hexgrad,
//! Apache-2.0, github.com/hexgrad/misaki), changed for Rust and for Fren; `phonemes/misaki.LICENSE` has its licence.

mod spoken;

use std::collections::HashMap;

pub use spoken::{cardinal, spoken};

const PRIMARY: char = 'ˈ';
const SECONDARY: char = 'ˌ';
const VOWELS: &str = "AIOQWYaiuæɑɒɔəɛɜɪʊʌᵻ";
const CONSONANTS: &str = "bdfhjklmnpstvwzðŋɡɹɾʃʒʤʧθ";
// The vowels before a "t" said as a flap in American English: "get it" is "ɡɛɾ ɪt".
const TAUS: &str = "AIOWYiuæɑəɛɪɹʊʌ";

/// Words Kokoro's dictionary doesn't hold, said as they should be: Fren's own names.
const OWN: &[(&str, &str)] = &[("ukoo", "ukˈO"), ("fren", "fɹˈɛn"), ("frens", "fɹˈɛnz"), ("fiti", "fˈiti"), ("kodjo", "kˈOʤO")];

/// Kokoro's dictionary: each English word, in small letters, and its sounds.
pub struct Lexicon {
    words: HashMap<String, String>,
}

impl Lexicon {
    /// The dictionary in sherpa-onnx's `lexicon-us-en.txt`: a word on each line, then its sounds one per space.
    pub fn read(text: &str) -> Lexicon {
        let mut words = HashMap::with_capacity(200_000);
        for line in text.lines() {
            let mut parts = line.split(' ');
            if let Some(word) = parts.next().filter(|word| !word.is_empty()) {
                let sounds: String = parts.collect();
                if !sounds.is_empty() {
                    words.entry(word.to_string()).or_insert(sounds);
                }
            }
        }
        for (word, sounds) in OWN {
            words.insert(word.to_string(), sounds.to_string());
        }
        Lexicon { words }
    }

    pub fn get(&self, word: &str) -> Option<&str> {
        self.words.get(word).map(String::as_str)
    }

    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

/// Where a word's sounds came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum From {
    Dictionary,
    /// Its stem was in the dictionary: "cats", "walked", "Fren's".
    Stem,
    /// Said a letter at a time: "USA", "J.".
    Letters,
    /// The engine's guess, for a word the dictionary doesn't hold.
    Guess,
    /// Nothing could say it, so it's left out.
    Nothing,
}

/// A word of a clause and how it's said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub word: String,
    pub sounds: String,
    pub from: From,
}

/// A piece of a clause: a word, a mark Kokoro reads as a pause or a tune, or a space.
#[derive(Debug, PartialEq)]
enum Piece {
    Word(String),
    Mark(char),
    Space,
}

/// The sounds Kokoro reads for `clause`, with `guess` asked for each word the dictionary can't say (its letters as
/// written; it answers in the same sounds, or None).
pub fn phonemes(clause: &str, lexicon: &Lexicon, guess: &mut dyn FnMut(&str) -> Option<String>) -> String {
    let (sounds, _) = said(clause, lexicon, guess);
    sounds
}

/// `phonemes`, with each word and where its sounds came from.
pub fn said(clause: &str, lexicon: &Lexicon, guess: &mut dyn FnMut(&str) -> Option<String>) -> (String, Vec<Said>) {
    let pieces = pieces(&spoken(clause));
    let mut sounds: Vec<String> = vec![String::new(); pieces.len()];
    let mut words = Vec::new();
    // From the end, so a word knows whether the next one starts with a vowel ("the apple", "to eat").
    let mut next_vowel: Option<bool> = None;
    let mut next_word: Option<String> = None;
    for at in (0..pieces.len()).rev() {
        match &pieces[at] {
            Piece::Word(word) => {
                let before = pieces[..at].iter().rev().find_map(|piece| match piece {
                    Piece::Word(word) => Some(word.as_str()),
                    Piece::Mark(_) => Some(""),
                    Piece::Space => None,
                });
                let context = Context {
                    before,
                    after: next_word.as_deref(),
                    next_vowel,
                    spelled: matches!(pieces.get(at + 1), Some(Piece::Mark('.'))),
                };
                let (said, from) = word_sounds(word, &context, lexicon, guess);
                next_vowel =
                    said.chars().find(|c| VOWELS.contains(*c) || CONSONANTS.contains(*c)).map(|c| VOWELS.contains(c)).or(next_vowel);
                next_word = Some(word.to_lowercase());
                words.push(Said { word: word.clone(), sounds: said.clone(), from });
                sounds[at] = said;
            }
            Piece::Mark(mark) => {
                if !matches!(mark, '"' | '“' | '”' | '(' | ')') {
                    next_vowel = None;
                    next_word = None;
                }
                sounds[at] = mark.to_string();
            }
            Piece::Space => sounds[at] = " ".to_string(),
        }
    }
    words.reverse();
    let joined: String = sounds.concat();
    // Kokoro v1.0 learned the flap as "T" and the glottal stop as "t", as misaki writes them for it.
    let joined = joined.replace('ɾ', "T").replace('ʔ', "t");
    (joined.split(' ').filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" "), words)
}

/// What's around a word: the word before it (empty after a mark), the next one, whether the next one starts with a
/// vowel, and whether a dot follows it.
struct Context<'a> {
    before: Option<&'a str>,
    after: Option<&'a str>,
    next_vowel: Option<bool>,
    spelled: bool,
}

/// The clause as words, marks and spaces; marks Kokoro doesn't read go, and so do other symbols.
fn pieces(text: &str) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let mut word = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let joins = |c: char| matches!(c, '\'' | '’' | '-');
        let inside = i > 0 && i + 1 < chars.len() && chars[i - 1].is_alphabetic() && chars[i + 1].is_alphabetic();
        if c.is_alphabetic() || (joins(c) && inside) || ((c == '\'' || c == '’') && !word.is_empty()) {
            word.push(if c == '’' { '\'' } else { c });
            continue;
        }
        if !word.is_empty() {
            pieces.push(Piece::Word(std::mem::take(&mut word)));
        }
        let piece = match c {
            ';' | ':' | ',' | '.' | '!' | '?' | '…' | '"' | '(' | ')' | '“' | '”' => Piece::Mark(c),
            '—' => Piece::Mark('—'),
            '-' | '–' => Piece::Mark(','),
            '«' => Piece::Mark('“'),
            '»' => Piece::Mark('”'),
            c if c.is_whitespace() => Piece::Space,
            _ => continue,
        };
        if piece == Piece::Space && matches!(pieces.last(), Some(Piece::Space) | None) {
            continue;
        }
        pieces.push(piece);
    }
    if !word.is_empty() {
        pieces.push(Piece::Word(word));
    }
    pieces
}

/// One word's sounds, and where they came from.
fn word_sounds(word: &str, context: &Context, lexicon: &Lexicon, guess: &mut dyn FnMut(&str) -> Option<String>) -> (String, From) {
    let word = plain_letters(word.trim_matches('\''));
    if word.is_empty() {
        return (String::new(), From::Nothing);
    }
    let lower = word.to_lowercase();
    if let Some(sounds) = small_word(&word, &lower, context) {
        return (sounds, From::Dictionary);
    }
    if let Some(sounds) = heteronym(&lower, context) {
        return (sounds.to_string(), From::Dictionary);
    }
    let letters = word.chars().count();
    let shouting = letters >= 2 && word.chars().all(|c| !c.is_lowercase()) && word.chars().any(char::is_uppercase);
    if shouting
        && (letters <= 3 || lexicon.get(&lower).is_none())
        && !word.contains('-')
        && let Some(sounds) = spelled(&lower, lexicon)
    {
        return (sounds, From::Letters);
    }
    if letters == 1
        && (context.spelled || word.chars().all(char::is_uppercase))
        && let Some(sounds) = spelled(&lower, lexicon)
    {
        return (sounds, From::Letters);
    }
    let stress = if word == lower {
        None
    } else if shouting {
        Some(2.0)
    } else {
        Some(0.5)
    };
    if let Some((sounds, from)) = known(&lower, lexicon) {
        return (apply_stress(&sounds, stress), from);
    }
    if let Some(sounds) = contracted(&lower, lexicon) {
        return (sounds, From::Stem);
    }
    if let Some(sounds) = joined(&word, lexicon) {
        return (sounds, From::Stem);
    }
    if word.contains('-') {
        return compound(&word, lexicon, guess);
    }
    match guess(&word) {
        Some(sounds) if !sounds.is_empty() => (sounds, From::Guess),
        _ => match spelled(&lower, lexicon) {
            Some(sounds) => (sounds, From::Letters),
            None => (String::new(), From::Nothing),
        },
    }
}

/// A word from the dictionary, or from its stem there.
fn known(lower: &str, lexicon: &Lexicon) -> Option<(String, From)> {
    if let Some(sounds) = lexicon.get(lower) {
        return Some((sounds.to_string(), From::Dictionary));
    }
    stemmed(lower, lexicon).map(|sounds| (sounds, From::Stem))
}

/// Words a dictionary can't say alone, since they sound different by what's next: "the apple", "to eat", "a cat".
fn small_word(word: &str, lower: &str, context: &Context) -> Option<String> {
    let vowel_next = context.next_vowel;
    Some(
        match lower {
            // "A." is a letter, as is a lone "A" with nothing after it.
            "a" if !context.spelled && (word != "A" || context.after.is_some()) => "ɐ",
            "an" => "ɐn",
            "the" => match vowel_next {
                Some(true) => "ði",
                _ => "ðə",
            },
            "to" => match vowel_next {
                Some(true) => "tʊ",
                Some(false) => "tə",
                None => "tˈu",
            },
            "i" if word == "I" && !context.spelled => "ˌI",
            "in" if context.after.is_some() => "ɪn",
            _ => return None,
        }
        .to_string(),
    )
}

/// A word the dictionary keeps one way when talk often says it the other: "I live here" and "a live show".
fn heteronym(lower: &str, context: &Context) -> Option<&'static str> {
    let before = context.before.unwrap_or("").to_lowercase();
    let after = context.after.unwrap_or("");
    let one_of = |word: &str, list: &[&str]| list.contains(&word);
    Some(match lower {
        "live" => {
            let shown = [
                "music",
                "show",
                "shows",
                "stream",
                "streams",
                "streaming",
                "event",
                "events",
                "chat",
                "audience",
                "band",
                "broadcast",
                "performance",
                "concert",
                "coverage",
                "demo",
                "feed",
                "sports",
                "tv",
                "television",
                "radio",
                "recording",
                "version",
                "action",
                "animals",
                "bait",
                "wire",
                "updates",
                "match",
                "game",
            ];
            let on_air = one_of(
                &before,
                &["go", "going", "went", "gone", "we're", "you're", "they're", "it's", "is", "are", "was", "were", "be", "been", "being"],
            );
            if one_of(after, &shown) || (on_air && context.after.is_none()) { "lˈIv" } else { "lˈɪv" }
        }
        "lives"
            if one_of(
                &before,
                &[
                    "he", "she", "it", "who", "that", "which", "everyone", "someone", "nobody", "one", "family", "brother", "sister",
                    "mother", "father", "mum", "mom", "dad", "friend",
                ],
            ) =>
        {
            "lˈɪvz"
        }
        "close" => {
            let verb_before = [
                "to", "please", "can", "could", "will", "would", "should", "must", "let's", "i'll", "we'll", "you'll", "don't", "didn't",
                "won't", "i", "we", "they", "you",
            ];
            let verb_after = [
                "the",
                "a",
                "an",
                "it",
                "this",
                "that",
                "my",
                "your",
                "his",
                "her",
                "our",
                "their",
                "them",
                "up",
                "down",
                "off",
                "out",
                "everything",
            ];
            if (one_of(&before, &verb_before) || one_of(after, &verb_after)) && after != "to" { "klˈOz" } else { "klˈOs" }
        }
        "used" if after == "to" => "jˈust",
        "use"
            if one_of(
                &before,
                &[
                    "a", "the", "no", "any", "of", "in", "its", "what's", "much", "some", "for", "good", "great", "little", "full",
                    "daily", "personal",
                ],
            ) =>
        {
            "jˈus"
        }
        "read"
            if one_of(
                &before,
                &[
                    "have", "has", "had", "been", "was", "were", "i've", "you've", "we've", "they've", "haven't", "hasn't", "hadn't",
                    "already", "just",
                ],
            ) =>
        {
            "ɹˈɛd"
        }
        "wind" if one_of(after, &["up", "down"]) => "wˈInd",
        _ => return None,
    })
}

/// A word made of a stem in the dictionary and an ending: "cats", "boxes", "walked", "wanted", "running", "Fren's".
fn stemmed(lower: &str, lexicon: &Lexicon) -> Option<String> {
    let has = |stem: &str| lexicon.get(stem).map(str::to_string);
    if let Some(stem) = lower.strip_suffix("'s") {
        return has(stem).map(|sounds| with_s(&sounds));
    }
    if let Some(stem) = lower.strip_suffix("s'") {
        return has(stem).map(|sounds| with_s(&sounds));
    }
    if lower.len() >= 3 && lower.ends_with('s') {
        if !lower.ends_with("ss")
            && let Some(sounds) = has(&lower[..lower.len() - 1])
        {
            return Some(with_s(&sounds));
        }
        if lower.len() > 4
            && lower.ends_with("es")
            && !lower.ends_with("ies")
            && let Some(sounds) = has(&lower[..lower.len() - 2])
        {
            return Some(with_s(&sounds));
        }
        if lower.len() > 4
            && let Some(stem) = lower.strip_suffix("ies")
            && let Some(sounds) = has(&format!("{stem}y"))
        {
            return Some(with_s(&sounds));
        }
    }
    if lower.len() >= 4 && lower.ends_with('d') {
        if !lower.ends_with("dd")
            && let Some(sounds) = has(&lower[..lower.len() - 1])
        {
            return Some(with_ed(&sounds));
        }
        if lower.len() > 4
            && lower.ends_with("ed")
            && !lower.ends_with("eed")
            && let Some(sounds) = has(&lower[..lower.len() - 2])
        {
            return Some(with_ed(&sounds));
        }
    }
    if lower.len() >= 5
        && let Some(stem) = lower.strip_suffix("ing")
    {
        if stem.len() > 2
            && let Some(sounds) = has(stem)
        {
            return Some(with_ing(&sounds));
        }
        if let Some(sounds) = has(&format!("{stem}e")) {
            return Some(with_ing(&sounds));
        }
        let doubled = stem.len() > 2 && stem.chars().last() == stem.chars().rev().nth(1);
        if doubled && let Some(sounds) = has(&stem[..stem.len() - 1]) {
            return Some(with_ing(&sounds));
        }
    }
    None
}

/// A word the dictionary holds with a contraction it doesn't: "would've", "that'd", "it'll".
fn contracted(lower: &str, lexicon: &Lexicon) -> Option<String> {
    let (stem, ending) = lower.rsplit_once('\'')?;
    let (stem, ending) = if ending == "t" && stem.ends_with('n') { (&stem[..stem.len() - 1], "n't") } else { (stem, ending) };
    let sounds = known(stem, lexicon)?.0;
    let after_vowel = sounds.chars().rev().find(|c| VOWELS.contains(*c) || CONSONANTS.contains(*c)).is_some_and(|c| VOWELS.contains(c));
    let added = match (ending, after_vowel) {
        ("ve", true) => "v",
        ("ve", false) => "əv",
        ("d", true) => "d",
        ("d", false) => "əd",
        ("ll", true) => "l",
        ("ll", false) => "əl",
        ("re", true) => "ɹ",
        ("re", false) => "əɹ",
        ("m", _) => "m",
        ("n't", _) => "ənt",
        _ => return None,
    };
    Some(format!("{sounds}{added}"))
}

/// A word joined from known words, each starting with a capital: "WhatsApp", "GitHub", "iPhone".
fn joined(word: &str, lexicon: &Lexicon) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for c in word.chars() {
        match parts.last_mut() {
            Some(part) if !(c.is_uppercase() && part.chars().last().is_some_and(char::is_lowercase)) => part.push(c),
            _ => parts.push(c.to_string()),
        }
    }
    if parts.len() < 2 {
        return None;
    }
    parts
        .iter()
        .map(|part| known(&part.to_lowercase(), lexicon).map(|(sounds, _)| sounds))
        .collect::<Option<Vec<_>>>()
        .map(|sounds| sounds.concat())
}

/// The sounds of a stem with "-s": "kæts", "dɔɡz", "bɑksᵻz".
fn with_s(stem: &str) -> String {
    match stem.chars().last() {
        Some(c) if "ptkfθ".contains(c) => format!("{stem}s"),
        Some(c) if "szʃʒʧʤ".contains(c) => format!("{stem}ᵻz"),
        _ => format!("{stem}z"),
    }
}

/// The sounds of a stem with "-ed": "wˈɔkt", "wˈɑnɾᵻd", "plˈAd".
fn with_ed(stem: &str) -> String {
    let chars: Vec<char> = stem.chars().collect();
    match chars.last() {
        Some(c) if "pkfθʃsʧ".contains(*c) => format!("{stem}t"),
        Some('d') => format!("{stem}ᵻd"),
        Some('t') if chars.len() >= 2 && TAUS.contains(chars[chars.len() - 2]) => format!("{}ɾᵻd", &stem[..stem.len() - 't'.len_utf8()]),
        Some('t') => format!("{stem}ᵻd"),
        _ => format!("{stem}d"),
    }
}

/// The sounds of a stem with "-ing": "ɹˈʌnɪŋ", "ɡˈɛɾɪŋ".
fn with_ing(stem: &str) -> String {
    let chars: Vec<char> = stem.chars().collect();
    if chars.len() >= 2 && chars[chars.len() - 1] == 't' && TAUS.contains(chars[chars.len() - 2]) {
        return format!("{}ɾɪŋ", &stem[..stem.len() - 't'.len_utf8()]);
    }
    format!("{stem}ɪŋ")
}

/// A word said a letter at a time, stressed on the last: "USA" is "jˌuˌɛsˈA".
fn spelled(lower: &str, lexicon: &Lexicon) -> Option<String> {
    let mut sounds = String::new();
    for letter in lower.chars().filter(|c| c.is_alphabetic()) {
        let said = if letter == 'a' { "ˈA" } else { lexicon.get(&letter.to_string())? };
        sounds.push_str(said);
    }
    let sounds = apply_stress(&sounds, Some(0.0));
    Some(match sounds.rfind(SECONDARY) {
        Some(at) => format!("{}{PRIMARY}{}", &sounds[..at], &sounds[at + SECONDARY.len_utf8()..]),
        None => sounds,
    })
}

/// A word with hyphens, each part said its own way. A respelling ("Oo-KOH", "Zoo-ree") is stressed on its capitals,
/// or on its first part.
fn compound(word: &str, lexicon: &Lexicon, guess: &mut dyn FnMut(&str) -> Option<String>) -> (String, From) {
    let parts: Vec<&str> = word.split('-').filter(|part| !part.is_empty()).collect();
    let loud = parts.iter().position(|part| part.chars().count() > 1 && part.chars().all(char::is_uppercase));
    let mut sounds = String::new();
    let mut from = From::Dictionary;
    for (i, part) in parts.iter().enumerate() {
        let lower = part.to_lowercase();
        let (said, came) = match known(&lower, lexicon) {
            Some(found) => found,
            None => match guess(&lower) {
                Some(guessed) if !guessed.is_empty() => (guessed, From::Guess),
                _ => (spelled(&lower, lexicon).unwrap_or_default(), From::Letters),
            },
        };
        if came != From::Dictionary {
            from = came;
        }
        let stressed = loud.map_or(i == 0, |loud| loud == i);
        sounds.push_str(&if stressed { apply_stress(&said, Some(2.0)) } else { apply_stress(&said, Some(-1.0)) });
    }
    (sounds, from)
}

/// Sounds with their stress raised or lowered, as misaki does: below -1 none, -1 only light stress, 0 or 0.5 a light
/// stress where there was none, 2 a full one.
fn apply_stress(sounds: &str, stress: Option<f32>) -> String {
    let Some(stress) = stress else {
        return sounds.to_string();
    };
    let has = |c: char| sounds.contains(c);
    let has_vowel = sounds.chars().any(|c| VOWELS.contains(c));
    if stress < -1.0 {
        return sounds.replace([PRIMARY, SECONDARY], "");
    }
    if stress == -1.0 || (stress <= 0.0 && has(PRIMARY)) {
        return sounds.replace(SECONDARY, "").replace(PRIMARY, &SECONDARY.to_string());
    }
    if stress <= 1.0 && !has(PRIMARY) && !has(SECONDARY) {
        return if has_vowel { stressed_at_vowel(sounds, SECONDARY) } else { sounds.to_string() };
    }
    if stress >= 1.0 && !has(PRIMARY) && has(SECONDARY) {
        return sounds.replace(SECONDARY, &PRIMARY.to_string());
    }
    if stress > 1.0 && !has(PRIMARY) && !has(SECONDARY) {
        return if has_vowel { stressed_at_vowel(sounds, PRIMARY) } else { sounds.to_string() };
    }
    sounds.to_string()
}

/// `mark` put just before the first vowel.
fn stressed_at_vowel(sounds: &str, mark: char) -> String {
    match sounds.find(|c: char| VOWELS.contains(c)) {
        Some(at) => format!("{}{mark}{}", &sounds[..at], &sounds[at..]),
        None => sounds.to_string(),
    }
}

/// The word in plain Latin letters, as the dictionary and the guesser know them: "café" is "cafe", "Ọlá" "Ola".
fn plain_letters(word: &str) -> String {
    word.chars()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'ạ' | 'ả' | 'ầ' | 'ấ' | 'ậ' => 'a',
            'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' | 'Ă' | 'Ą' | 'Ạ' => 'A',
            'ç' | 'ć' | 'č' => 'c',
            'Ç' | 'Ć' | 'Č' => 'C',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' | 'ẹ' | 'ẽ' | 'ề' | 'ế' | 'ệ' | 'ɛ' => 'e',
            'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ė' | 'Ę' | 'Ě' | 'Ẹ' | 'Ɛ' => 'E',
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'į' | 'ị' => 'i',
            'Ì' | 'Í' | 'Î' | 'Ï' | 'Ĩ' | 'Ī' | 'Į' | 'Ị' => 'I',
            'ñ' | 'ń' | 'ň' | 'ŋ' => 'n',
            'Ñ' | 'Ń' | 'Ň' | 'Ŋ' => 'N',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' | 'ọ' | 'ơ' | 'ồ' | 'ố' | 'ộ' | 'ɔ' => 'o',
            'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' | 'Ő' | 'Ọ' | 'Ơ' | 'Ɔ' => 'O',
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ů' | 'ű' | 'ư' | 'ụ' => 'u',
            'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ũ' | 'Ū' | 'Ů' | 'Ű' | 'Ư' | 'Ụ' => 'U',
            'ý' | 'ÿ' => 'y',
            'Ý' | 'Ÿ' => 'Y',
            'ś' | 'š' | 'ș' | 'ş' | 'ṣ' => 's',
            'Ś' | 'Š' | 'Ș' | 'Ş' | 'Ṣ' => 'S',
            'ź' | 'ż' | 'ž' => 'z',
            'Ź' | 'Ż' | 'Ž' => 'Z',
            'ł' => 'l',
            'Ł' => 'L',
            'đ' | 'ď' => 'd',
            'Đ' | 'Ď' => 'D',
            'ğ' => 'g',
            'Ğ' => 'G',
            'ř' => 'r',
            'Ř' => 'R',
            'ť' | 'ț' | 'ţ' => 't',
            'Ť' | 'Ț' | 'Ţ' => 'T',
            'ß' => 's',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lexicon() -> Lexicon {
        Lexicon::read(
            "hello h ə l ˈ O\nworld w ˈ ɜ ɹ l d\ncat k ˈ æ t\nbox b ˈ ɑ k s\nwalk w ˈ ɔ k\nwant w ˈ ɑ n t\nrun ɹ ˈ ʌ n\nmake m ˈ A k\n\
             apple ˈ æ p ə l\npear p ˈ ɛ ɹ\neat ˈ i t\ngo ɡ ˈ O\nlive l ˈ I v\nclose k l ˈ O s\nused j ˈ u z d\nthe ð i\nto t u\n\
             a A\nu j ˈ u\ns ˈ ɛ s\nk k ˈ A\no ˈ O\ndee d ˈ i\nnasa n ˈ æ s ə\nfive f ˈ I v\ndollars d ˈ ɑ l ə ɹ z\nis ˈ ɪ z\nit ɪ t\n\
             get ɡ ˈ ɛ t\nwater w ˈ ɔ t ə ɹ\nmusic m j ˈ u z ɪ k\ndoor d ˈ ɔ ɹ\ni ˈ I\nhere h ˈ ɪ ɹ\ndot d ˈ ɑ t\n\
             network n ˈ ɛ t w ˌ ɜ ɹ k\nat ˈ æ t",
        )
    }

    fn sounds(clause: &str) -> String {
        phonemes(clause, &lexicon(), &mut |word| Some(format!("<{word}>")))
    }

    #[test]
    fn words_come_from_the_dictionary_with_their_marks() {
        assert_eq!(sounds("Hello, world!"), "həlˈO, wˈɜɹld!");
        assert_eq!(sounds("Is it here?"), "ˈɪz ɪt hˈɪɹ?");
        assert_eq!(sounds("“Hello” (world)"), "“həlˈO” (wˈɜɹld)");
    }

    #[test]
    fn small_words_change_with_the_next_one() {
        assert_eq!(sounds("the apple, the pear"), "ði ˈæpəl, ðə pˈɛɹ");
        assert_eq!(sounds("to eat, to go"), "tʊ ˈit, tə ɡˈO");
        assert_eq!(sounds("a cat"), "ɐ kˈæt");
        assert_eq!(sounds("I go"), "ˌI ɡˈO");
    }

    #[test]
    fn heteronyms_by_the_words_around_them() {
        assert_eq!(sounds("I live here"), "ˌI lˈɪv hˈɪɹ");
        assert_eq!(sounds("live music"), "lˈIv mjˈuzɪk");
        assert_eq!(sounds("close the door"), "klˈOz ðə dˈɔɹ");
        assert_eq!(sounds("it is close"), "ɪt ˈɪz klˈOs");
        assert_eq!(sounds("I used to run"), "ˌI jˈust tə ɹˈʌn");
    }

    #[test]
    fn endings_on_known_stems() {
        assert_eq!(sounds("cats, boxes"), "kˈæts, bˈɑksᵻz");
        assert_eq!(sounds("walked, wanted"), "wˈɔkt, wˈɑntᵻd");
        assert_eq!(sounds("running, making, getting"), "ɹˈʌnɪŋ, mˈAkɪŋ, ɡˈɛTɪŋ");
        assert_eq!(sounds("the cat's"), "ðə kˈæts");
    }

    #[test]
    fn letters_names_and_guesses() {
        assert_eq!(sounds("USA"), "jˌuˌɛsˈA");
        assert_eq!(sounds("NASA"), "nˈæsə");
        assert_eq!(sounds("U. K."), "jˈu. kˈA.");
        assert_eq!(sounds("Ukoo"), "ukˈO");
        assert_eq!(sounds("Fren's"), "fɹˈɛnz");
        assert_eq!(sounds("at ukoo.network."), "ˈæt ukˈO dˈɑt nˈɛtwˌɜɹk.", "the site's address, oo-KOH dot network");
        assert_eq!(sounds("Wanjiru"), "<Wanjiru>");
        assert_eq!(sounds("Ọlá"), "<Ola>");
    }

    #[test]
    fn contractions_and_joined_words() {
        assert_eq!(sounds("it'd, cat'll"), "ɪtəd, kˈætəl");
        assert_eq!(sounds("WalkMake"), "wˈɔkmˈAk");
        assert_eq!(sounds("goKat"), "<goKat>", "joined only from known words");
    }

    #[test]
    fn respellings_stress_their_capitals() {
        assert_eq!(sounds("Oo-KOH"), "<oo><koh>");
        assert_eq!(sounds("Kah-dee"), "<kˈah>dˌi");
    }

    #[test]
    fn numbers_and_flaps() {
        assert_eq!(sounds("It is 5 dollars"), "ˌɪt ˈɪz fˈIv dˈɑləɹz", "a capital lends a light stress");
        assert_eq!(sounds("get it, water"), "ɡˈɛt ɪt, wˈɔtəɹ");
    }

    #[test]
    fn nothing_known_is_spelled_and_symbols_go() {
        let mut none = |_: &str| None;
        assert_eq!(phonemes("Sku", &lexicon(), &mut none), "ˌɛskˌAjˈu");
        assert_eq!(phonemes("hello 🙂 world", &lexicon(), &mut none), "həlˈO wˈɜɹld");
    }
}
