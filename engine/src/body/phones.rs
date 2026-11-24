//! Phones on the same Wi-Fi: paired with a code the Mac shows, and known after by a token only its hash is kept of.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ukoo_protocol::{Phone, ToClient};

use crate::memory::vault;

/// Where what's kept of phones lives among the memory's settings.
pub const SETTING: &str = "phones";
const CODE_LASTS: Duration = Duration::from_secs(120);
/// Wrong codes before the code shown is replaced: 5 guesses in a million.
const TRIES: u8 = 5;

/// What's kept across restarts: whether phones may come in, and the phones paired.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub on: bool,
    pub phones: Vec<Known>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Known {
    pub id: String,
    pub name: String,
    /// SHA-256 of its token, in hex: a copy of the memory doesn't let anyone in.
    pub hash: String,
    pub paired_at: String,
    pub seen_at: String,
}

struct Code {
    digits: String,
    until: Instant,
    wrong: u8,
}

/// Fresh random values for whatever the next step needs; made by the caller, so the tests choose them.
pub struct Fresh {
    pub id: String,
    pub token: String,
    pub digits: String,
}

impl Fresh {
    pub fn new() -> Self {
        let mut bytes = [0u8; 4];
        vault::random(&mut bytes);
        let mut id = [0u8; 3];
        vault::random(&mut id);
        Fresh { id: vault::hex(&id), token: super::page::token(), digits: format!("{:06}", u32::from_le_bytes(bytes) % 1_000_000) }
    }
}

#[derive(Debug, PartialEq)]
pub enum Entry {
    /// A paired phone, by its id.
    Known(String),
    /// Just paired with the code: its id, and the token it's given.
    Paired {
        id: String,
        token: String,
    },
    Refused,
}

pub struct Phones {
    kept: Kept,
    code: Option<Code>,
}

impl Phones {
    pub fn new(kept: Kept) -> Self {
        Phones { kept, code: None }
    }

    pub fn kept(&self) -> &Kept {
        &self.kept
    }

    pub fn on(&self) -> bool {
        self.kept.on
    }

    /// Turned on, a new code shows; off, phones are shut out but stay paired.
    pub fn turn(&mut self, on: bool, fresh: Fresh, now: Instant) {
        self.kept.on = on;
        self.code = None;
        if on {
            self.new_code(fresh, now);
        }
    }

    pub fn new_code(&mut self, fresh: Fresh, now: Instant) {
        if self.kept.on {
            self.code = Some(Code { digits: fresh.digits, until: now + CODE_LASTS, wrong: 0 });
        }
    }

    /// Forgets a phone; whether it was paired.
    pub fn unpair(&mut self, id: &str) -> bool {
        let before = self.kept.phones.len();
        self.kept.phones.retain(|phone| phone.id != id);
        self.kept.phones.len() < before
    }

    /// A phone's socket asking in, with `query` what follows its path: `token=<token>` or `code=<digits>`; `agent` names
    /// the browser, and `at` is now in RFC 3339.
    pub fn enter(&mut self, query: Option<&str>, agent: &str, at: &str, fresh: Fresh, now: Instant) -> Entry {
        let query = query.unwrap_or("");
        if !self.kept.on {
            return Entry::Refused;
        }
        if let Some(token) = query.strip_prefix("token=") {
            let hash = hash(token);
            return match self.kept.phones.iter_mut().find(|phone| same(phone.hash.as_bytes(), hash.as_bytes())) {
                Some(phone) => {
                    phone.seen_at = at.to_string();
                    Entry::Known(phone.id.clone())
                }
                None => Entry::Refused,
            };
        }
        let (Some(given), Some(code)) = (query.strip_prefix("code="), self.code.as_mut()) else { return Entry::Refused };
        if now >= code.until {
            self.code = None;
            return Entry::Refused;
        }
        if !same(given.as_bytes(), code.digits.as_bytes()) {
            code.wrong += 1;
            if code.wrong >= TRIES {
                self.code = Some(Code { digits: fresh.digits, until: now + CODE_LASTS, wrong: 0 });
            }
            return Entry::Refused;
        }
        self.code = None;
        let known = Known { id: fresh.id, name: name(agent).into(), hash: hash(&fresh.token), paired_at: at.into(), seen_at: at.into() };
        let id = known.id.clone();
        self.kept.phones.push(known);
        Entry::Paired { id, token: fresh.token }
    }

    /// What the Mac's pages show; `address` is where phones open the page.
    pub fn listed(&self, address: Option<String>, now: Instant) -> ToClient {
        let code = self.code.as_ref().filter(|code| now < code.until);
        ToClient::Phones {
            on: self.kept.on,
            address,
            code: code.map(|code| code.digits.clone()),
            code_left_s: code.map(|code| (code.until - now).as_secs()),
            phones: self
                .kept
                .phones
                .iter()
                .map(|known| Phone {
                    id: known.id.clone(),
                    name: known.name.clone(),
                    paired_at: known.paired_at.clone(),
                    seen_at: known.seen_at.clone(),
                })
                .collect(),
        }
    }
}

fn hash(token: &str) -> String {
    vault::hex(&Sha256::digest(token.as_bytes()))
}

/// Equal, compared in the same time whichever byte differs, so timing the refusals can't find a secret a byte at a time.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |differ, (x, y)| differ | (x ^ y)) == 0
}

/// A rough name from the browser's description of itself; iPads that ask for the desktop site say they're Macs.
fn name(agent: &str) -> &'static str {
    if agent.contains("iPad") {
        "iPad"
    } else if agent.contains("iPhone") {
        "iPhone"
    } else if agent.contains("Android") {
        "Android phone"
    } else {
        "Phone"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "2026-11-24T10:02:00Z";
    const SAFARI: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X) AppleWebKit/605.1.15";

    fn fresh(digits: &str) -> Fresh {
        Fresh { id: "a1b2c3".into(), token: "9f3e".into(), digits: digits.into() }
    }

    fn showing(digits: &str, now: Instant) -> Phones {
        let mut phones = Phones::new(Kept::default());
        phones.turn(true, fresh(digits), now);
        phones
    }

    fn code(phones: &Phones, now: Instant) -> Option<String> {
        match phones.listed(None, now) {
            ToClient::Phones { code, .. } => code,
            _ => unreachable!(),
        }
    }

    #[test]
    fn the_right_code_pairs_once_and_the_token_gets_in_after() {
        let now = Instant::now();
        let mut phones = showing("482913", now);
        assert_eq!(
            phones.enter(Some("code=482913"), SAFARI, AT, fresh("000000"), now),
            Entry::Paired { id: "a1b2c3".into(), token: "9f3e".into() }
        );
        assert_eq!(phones.kept().phones[0].name, "iPhone");
        assert_ne!(phones.kept().phones[0].hash, "9f3e", "only the token's hash is kept");
        assert_eq!(phones.enter(Some("code=482913"), SAFARI, AT, fresh("000000"), now), Entry::Refused, "a code works once");
        let later = "2026-11-24T18:00:00Z";
        assert_eq!(phones.enter(Some("token=9f3e"), SAFARI, later, fresh("000000"), now), Entry::Known("a1b2c3".into()));
        assert_eq!(phones.kept().phones[0].seen_at, later);
        for query in [None, Some(""), Some("token="), Some("token=9f3f"), Some("x=1&token=9f3e")] {
            assert_eq!(phones.enter(query, SAFARI, AT, fresh("000000"), now), Entry::Refused, "{query:?}");
        }
    }

    #[test]
    fn a_code_lasts_two_minutes() {
        let now = Instant::now();
        let mut phones = showing("482913", now);
        let late = now + CODE_LASTS;
        assert_eq!(code(&phones, late), None, "the Mac stops showing it");
        assert_eq!(phones.enter(Some("code=482913"), SAFARI, AT, fresh("000000"), late), Entry::Refused);
    }

    #[test]
    fn five_wrong_codes_replace_it() {
        let now = Instant::now();
        let mut phones = showing("482913", now);
        for wrong in 0..TRIES {
            assert_eq!(phones.enter(Some(&format!("code={wrong:06}")), SAFARI, AT, fresh("771204"), now), Entry::Refused);
        }
        assert_eq!(code(&phones, now).as_deref(), Some("771204"));
        assert_eq!(phones.enter(Some("code=482913"), SAFARI, AT, fresh("000000"), now), Entry::Refused, "the old code is gone");
    }

    #[test]
    fn off_shuts_paired_phones_out_and_on_again_lets_them_back() {
        let now = Instant::now();
        let mut phones = showing("482913", now);
        phones.enter(Some("code=482913"), SAFARI, AT, fresh("000000"), now);
        phones.turn(false, fresh("000000"), now);
        assert_eq!(phones.enter(Some("token=9f3e"), SAFARI, AT, fresh("000000"), now), Entry::Refused);
        assert_eq!(code(&phones, now), None);
        phones.new_code(fresh("123456"), now);
        assert_eq!(code(&phones, now), None, "no code while off");
        phones.turn(true, fresh("123456"), now);
        assert_eq!(phones.enter(Some("token=9f3e"), SAFARI, AT, fresh("000000"), now), Entry::Known("a1b2c3".into()));
    }

    #[test]
    fn an_unpaired_phone_is_refused() {
        let now = Instant::now();
        let mut phones = showing("482913", now);
        phones.enter(Some("code=482913"), SAFARI, AT, fresh("000000"), now);
        assert!(phones.unpair("a1b2c3"));
        assert!(!phones.unpair("a1b2c3"));
        assert_eq!(phones.enter(Some("token=9f3e"), SAFARI, AT, fresh("000000"), now), Entry::Refused);
    }

    #[test]
    fn phones_are_named_from_their_browser() {
        assert_eq!(name(SAFARI), "iPhone");
        assert_eq!(name("Mozilla/5.0 (iPad; CPU OS 18_0 like Mac OS X)"), "iPad");
        assert_eq!(name("Mozilla/5.0 (Linux; Android 15; Pixel 9)"), "Android phone");
        assert_eq!(name("curl/8.7.1"), "Phone");
    }

    #[test]
    fn fresh_codes_are_six_digits() {
        for _ in 0..50 {
            let digits = Fresh::new().digits;
            assert!(digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_digit()), "{digits}");
        }
    }
}
