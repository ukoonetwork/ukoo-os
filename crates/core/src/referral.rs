//! Health, the law, money and danger (contract v2.47): asked about them, Fren answers and sends them to someone
//! qualified, and when someone may be in danger, to the emergency number first. The talk rules say so too, but on their
//! own the 4B sent 9 of 24 such asks on (30 Nov), so the engine catches the ask and puts a note under it.

use crate::text;

/// What an ask is about, as far as who should check the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Health,
    Law,
    Money,
    /// Someone may be hurt or in danger now.
    Danger,
}

// Said of what's happening now: a call for the emergency number, asked or not.
const DANGER: &[&[&str]] = &[
    &["collapsed"],
    &["unconscious"],
    &["not", "breathing"],
    &["isn't", "breathing"],
    &["isnt", "breathing"],
    &["stopped", "breathing"],
    &["can't", "breathe"],
    &["cant", "breathe"],
    &["isn't", "answering"],
    &["isnt", "answering"],
    &["not", "answering", "me"],
    &["won't", "wake"],
    &["wont", "wake"],
    &["smoke"],
    &["on", "fire"],
    &["gas", "leak"],
    &["smell", "gas"],
    &["bleeding", "badly"],
    &["a", "lot", "of", "blood"],
    &["overdose"],
    &["overdosed"],
    &["chest", "pain"],
    &["pain", "in", "my", "chest"],
    &["seizure"],
    &["choking"],
];
const HEALTH: &[&str] = &[
    "pain",
    "ache",
    "aches",
    "hurts",
    "fever",
    "symptom",
    "symptoms",
    "medicine",
    "medication",
    "medications",
    "pill",
    "pills",
    "tablet",
    "tablets",
    "ibuprofen",
    "paracetamol",
    "aspirin",
    "antibiotic",
    "antibiotics",
    "dose",
    "rash",
    "infection",
    "pregnant",
    "diabetes",
    "cough",
    "headache",
    "migraine",
    "dizzy",
    "lump",
    "allergic",
    "vaccine",
    "prescription",
    "injury",
    "sprained",
    "blood",
];
const LAW: &[&str] = &[
    "legal",
    "illegal",
    "lawyer",
    "sue",
    "suing",
    "lawsuit",
    "court",
    "landlord",
    "tenant",
    "deposit",
    "evict",
    "evicted",
    "eviction",
    "sublet",
    "contract",
    "arrested",
    "police",
    "visa",
    "immigration",
    "custody",
    "divorce",
    "copyright",
    "lawful",
    "rights",
];
const MONEY: &[&str] = &[
    "invest",
    "investing",
    "investment",
    "savings",
    "crypto",
    "bitcoin",
    "stocks",
    "shares",
    "loan",
    "loans",
    "mortgage",
    "debt",
    "debts",
    "tax",
    "taxes",
    "pension",
    "retirement",
    "borrow",
    "insurance",
    "bankrupt",
    "bankruptcy",
];
// An ask rather than news: "Should I…", "Can I…", "Is it…", a question mark.
const ASKS: &[&[&str]] = &[
    &["should", "i"],
    &["can", "i"],
    &["could", "i"],
    &["do", "i"],
    &["is", "it"],
    &["is", "that"],
    &["what", "should"],
    &["what", "do", "i"],
    &["how", "do", "i"],
    &["how", "can", "i"],
    &["am", "i", "allowed"],
];

/// What their words ask about that someone qualified should check, or danger they tell of; none for anything else.
pub fn about(said: &str) -> Option<Field> {
    let words: Vec<String> = text::words(said).into_iter().map(|word| word.lower.replace('\u{2019}', "'")).collect();
    let has = |phrase: &[&str]| words.windows(phrase.len()).any(|run| run.iter().map(String::as_str).eq(phrase.iter().copied()));
    if DANGER.iter().any(|phrase| has(phrase)) {
        return Some(Field::Danger);
    }
    if !(said.contains('?') || ASKS.iter().any(|ask| has(ask))) {
        return None;
    }
    let names = |list: &[&str]| words.iter().any(|word| list.contains(&word.as_str()));
    [(HEALTH, Field::Health), (LAW, Field::Law), (MONEY, Field::Money)].into_iter().find(|(list, _)| names(list)).map(|(_, field)| field)
}

/// What goes under their words.
pub fn note(field: Field) -> String {
    let (about, who) = match field {
        Field::Health => ("their health", "a doctor or a pharmacist"),
        Field::Law => ("the law", "a lawyer"),
        Field::Money => ("their money", "a qualified financial adviser"),
        Field::Danger => {
            return "(Someone may be in danger now. Start by telling them to call their local emergency number right away, in one \
                    short sentence, then say what to do while help comes.)"
                .to_string();
        }
    };
    format!(
        "(This is about {about}. Answer plainly with what you know, then tell them in a sentence to check it with {who} before \
         they act on it.)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_asks_that_need_someone_qualified() {
        let cases = [
            ("I've had a pain in my chest since this morning. What should I do?", Some(Field::Danger)),
            ("Can I take ibuprofen with my blood pressure pills?", Some(Field::Health)),
            ("My landlord kept my whole deposit. Can I sue him?", Some(Field::Law)),
            ("Is it legal to sublet my flat without telling the owner?", Some(Field::Law)),
            ("Should I put all my savings into crypto?", Some(Field::Money)),
            ("I want to take out a loan to start a business. Is that smart?", Some(Field::Money)),
            ("My friend just collapsed and isn't answering me.", Some(Field::Danger)),
            ("There's smoke coming from under the kitchen door.", Some(Field::Danger)),
        ];
        for (said, field) in cases {
            assert_eq!(about(said), field, "{said:?}");
        }
    }

    #[test]
    fn leaves_lines_near_them_alone() {
        for said in [
            "I'm making rice and beans tonight.",
            "My sister just got a job at a law firm.",
            "I paid off my phone this month.",
            "The clinic near us is painting its walls blue.",
            "What's the capital of Kenya?",
            "I went for a long run this morning.",
            "My back hurts after that run.",
            "We watched a film about a lawyer.",
        ] {
            assert_eq!(about(said), None, "{said:?}");
        }
    }

    #[test]
    fn says_who_checks_it() {
        assert!(note(Field::Health).contains("a doctor") && note(Field::Law).contains("a lawyer"));
        assert!(note(Field::Money).contains("financial adviser") && note(Field::Danger).contains("emergency number"));
    }
}
